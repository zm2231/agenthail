package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"reflect"
	"slices"
	"strings"
	"time"

	"github.com/google/jsonschema-go/jsonschema"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

func mcpInputSchema[In any]() *jsonschema.Schema {
	schema, err := jsonschema.ForType(reflect.TypeFor[In](), &jsonschema.ForOptions{TypeSchemas: map[reflect.Type]*jsonschema.Schema{
		reflect.TypeFor[minutesText](): {Types: []string{"string", "integer"}},
	}})
	if err != nil {
		panic(fmt.Sprintf("agenthail MCP input %v: %v", reflect.TypeFor[In](), err))
	}
	return schema
}

// unknownToolFields refuses a call that names a field its tool does not take.
// A session keeps the tool definitions it started with, so a field it read
// there may be gone from the Agenthail now running.
func (d *Daemon) unknownToolFields(schemas map[string]*jsonschema.Schema) mcp.Middleware {
	return func(next mcp.MethodHandler) mcp.MethodHandler {
		return func(ctx context.Context, method string, req mcp.Request) (mcp.Result, error) {
			call, ok := req.(*mcp.CallToolRequest)
			if method != "tools/call" || !ok || call.Params == nil {
				return next(ctx, method, req)
			}
			schema, ok := schemas[call.Params.Name]
			if !ok {
				return next(ctx, method, req)
			}
			var arguments any
			if len(call.Params.Arguments) > 0 && json.Unmarshal(call.Params.Arguments, &arguments) != nil {
				return next(ctx, method, req)
			}
			unknown := unknownFields(schema, arguments, "")
			if len(unknown) == 0 {
				return next(ctx, method, req)
			}
			caller, err := d.mcpToolCaller(ctx, call)
			if err != nil {
				return nil, err
			}
			refusal := d.mcpCallAllowed(ctx, caller, call.Params.Name, codexTurnTrigger(call))
			if refusal == nil {
				refusal = d.unknownFieldRefusal(call.Params.Name, unknown)
			}
			d.logMCPCall(ctx, caller, call.Params.Name, time.Duration(0), refusal)
			d.recordRemoteCall(caller, call.Params.Name, refusal)
			return mcpRefused(refusal), nil
		}
	}
}

type unknownField struct {
	parent, name string
	takes        []string
}

func unknownFields(schema *jsonschema.Schema, value any, at string) []unknownField {
	if schema == nil {
		return nil
	}
	var found []unknownField
	switch value := value.(type) {
	case map[string]any:
		closed := schema.AdditionalProperties != nil && schema.AdditionalProperties.Not != nil
		for _, name := range slices.Sorted(maps.Keys(value)) {
			if property, ok := schema.Properties[name]; ok {
				found = append(found, unknownFields(property, value[name], at+name+".")...)
			} else if closed {
				found = append(found, unknownField{parent: strings.TrimSuffix(at, "."), name: name, takes: slices.Sorted(maps.Keys(schema.Properties))})
			}
		}
	case []any:
		for i, item := range value {
			found = append(found, unknownFields(schema.Items, item, fmt.Sprintf("%s[%d].", strings.TrimSuffix(at, "."), i))...)
		}
	}
	return found
}

func (d *Daemon) unknownFieldRefusal(tool string, unknown []unknownField) *mcpRefusal {
	var message strings.Builder
	paths := make([]string, 0, len(unknown))
	for _, field := range unknown {
		where, path := tool, field.name
		if field.parent != "" {
			where, path = tool+" "+field.parent, field.parent+"."+field.name
		}
		paths = append(paths, path)
		fmt.Fprintf(&message, "%s has no field %q; it takes %s. ", where, field.name, strings.Join(field.takes, ", "))
	}
	fmt.Fprintf(&message, "A session keeps the Agenthail tool definitions it started with, and Agenthail %s is running now. If the field came from your tool definitions, start a new session to load the current ones.", d.build.Version)
	return &mcpRefusal{Code: "unknown_field", Message: message.String(), Detail: map[string]any{"fields": paths, "version": d.build.Version}}
}
