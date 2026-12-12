package codexsurface

import (
	"context"
	"errors"
	"fmt"
	"regexp"
	"time"
)

const (
	codexServicesWalkVisits = 2000
	codexServicesGroup      = "agenthail-codex-services"
)

var codexServicesWalkTime = 8 * time.Second

const codexServicesPresentJS = `(()=>{const h=globalThis.__agenthailCodexAppServices;try{const s=h&&h.exports[h.name];return !!(s&&s.appServer&&typeof s.appServer.request==='function'&&typeof s.appServer.respond==='function')}catch{return false}})()`

const codexServicesListenersJS = `(()=>{const out=[];for(const target of [window,document]){const all=getEventListeners(target);for(const type of Object.keys(all))for(const l of all[type])if(typeof l.listener==='function')out.push(l.listener)}return out})()`

const codexModuleRuntimeTestJS = `function(){try{return typeof this==='function'&&!!this.m&&typeof this.m==='object'&&!!this.c&&typeof this.c==='object'&&typeof this.d==='function'&&typeof this.o==='function'}catch{return false}}`

// Reads only modules already in the runtime's cache, so no module code runs.
const codexServicesAdoptJS = `function(){for(const id of Object.keys(this.c)){let exports;try{exports=this.c[id]&&this.c[id].exports}catch{continue}if(!exports||typeof exports!=='object')continue;let names;try{names=Object.keys(exports)}catch{continue}for(const name of names){try{const v=exports[name];if(v&&typeof v==='object'&&v.appServerManagers&&v.appServer&&typeof v.appServer.request==='function'&&typeof v.appServer.respond==='function'){Object.defineProperty(globalThis,'__agenthailCodexAppServices',{value:{exports,name},configurable:true,enumerable:false,writable:true});return true}}catch{}}}return false}`

const codexDesktopVersionJS = `(()=>{try{return navigator.userAgent}catch{return ''}})()`

var codexDesktopVersionPattern = regexp.MustCompile(`Codex Desktop/([^\s;)]+)`)

var errCodexServicesMissing = errors.New("app-server service not found")

// Desktop's bundler keeps its module runtime in closures, reachable only through the page's own listeners.
func (c *Codex) ensureAppServices(ctx context.Context, conn *cdpConn) error {
	if present, err := conn.evaluate(ctx, codexServicesPresentJS, 2*time.Second); err == nil && present == true {
		return nil
	}
	err := c.adoptAppServices(ctx, conn)
	_, _ = conn.command(context.Background(), "Runtime.releaseObjectGroup", map[string]any{"objectGroup": codexServicesGroup}, time.Second)
	if err == nil {
		return nil
	}
	if !errors.Is(err, errCodexServicesMissing) {
		return fmt.Errorf("find Codex Desktop's app-server service: %w", err)
	}
	version := "this build"
	if ua, _ := conn.evaluate(ctx, codexDesktopVersionJS, time.Second); ua != nil {
		if match := codexDesktopVersionPattern.FindStringSubmatch(fmt.Sprint(ua)); match != nil {
			version = match[1]
		}
	}
	return &codexDesktopUnsupportedError{Version: version}
}

type codexDesktopUnsupportedError struct{ Version string }

func (e *codexDesktopUnsupportedError) Error() string {
	return fmt.Sprintf("Codex Desktop %s: its app-server service was not found in the renderer, so Agenthail cannot reach its sessions; Agenthail does not support this Codex Desktop build yet", e.Version)
}

// The budget is checked between commands: cancelling a CDP command closes its connection.
func (c *Codex) adoptAppServices(ctx context.Context, conn *cdpConn) error {
	walk := &codexServicesWalk{conn: conn, deadline: time.Now().Add(codexServicesWalkTime)}
	listeners, err := walk.command(ctx, "Runtime.evaluate", map[string]any{
		"expression":            codexServicesListenersJS,
		"includeCommandLineAPI": true,
		"objectGroup":           codexServicesGroup,
	})
	if err != nil {
		return err
	}
	queue, err := walk.elementIDs(ctx, cdpObjectID(listeners["result"]))
	if err != nil {
		return err
	}
	seen := map[string]bool{}
	for visits := 0; len(queue) > 0 && visits < codexServicesWalkVisits; visits++ {
		fn := queue[0]
		queue = queue[1:]
		if ok, err := walk.callOn(ctx, fn, codexModuleRuntimeTestJS); err != nil {
			return err
		} else if ok == true {
			adopted, err := walk.callOn(ctx, fn, codexServicesAdoptJS)
			if err != nil {
				return err
			}
			if adopted == true {
				return nil
			}
			return errCodexServicesMissing
		}
		closures, err := walk.closureFunctions(ctx, fn, seen)
		if err != nil {
			return err
		}
		queue = append(queue, closures...)
	}
	return errCodexServicesMissing
}

type codexServicesWalk struct {
	conn     *cdpConn
	deadline time.Time
}

func (w *codexServicesWalk) command(ctx context.Context, method string, params map[string]any) (map[string]any, error) {
	remaining := time.Until(w.deadline)
	if remaining <= 0 {
		return nil, errCodexServicesMissing
	}
	result, err := w.conn.command(ctx, method, params, min(remaining, 2*time.Second))
	if err != nil && ctx.Err() == nil && !time.Now().Before(w.deadline) {
		return nil, errCodexServicesMissing
	}
	return result, err
}

func cdpObjectID(value any) string {
	object, _ := value.(map[string]any)
	id, _ := object["objectId"].(string)
	return id
}

func (c *codexServicesWalk) properties(ctx context.Context, objectID string) (map[string]any, error) {
	return c.command(ctx, "Runtime.getProperties", map[string]any{"objectId": objectID, "ownProperties": true})
}

func (c *codexServicesWalk) elementIDs(ctx context.Context, arrayID string) ([]string, error) {
	if arrayID == "" {
		return nil, nil
	}
	props, err := c.properties(ctx, arrayID)
	if err != nil {
		return nil, err
	}
	var ids []string
	for _, entry := range cdpEntries(props["result"]) {
		if name, _ := entry["name"].(string); name == "" || name[0] < '0' || name[0] > '9' {
			continue
		}
		if id := cdpObjectID(entry["value"]); id != "" {
			ids = append(ids, id)
		}
	}
	return ids, nil
}

func (c *codexServicesWalk) closureFunctions(ctx context.Context, fn string, seen map[string]bool) ([]string, error) {
	props, err := c.properties(ctx, fn)
	if err != nil {
		return nil, err
	}
	var scopesID string
	for _, entry := range cdpEntries(props["internalProperties"]) {
		if entry["name"] == "[[Scopes]]" {
			scopesID = cdpObjectID(entry["value"])
		}
	}
	if scopesID == "" {
		return nil, nil
	}
	scopes, err := c.properties(ctx, scopesID)
	if err != nil {
		return nil, err
	}
	var found []string
	for _, scope := range cdpEntries(scopes["result"]) {
		value, _ := scope["value"].(map[string]any)
		description, _ := value["description"].(string)
		id := cdpObjectID(value)
		if id == "" || description == "Global" || description == "Script" {
			continue
		}
		vars, err := c.properties(ctx, id)
		if err != nil {
			return nil, err
		}
		for _, v := range cdpEntries(vars["result"]) {
			value, _ := v["value"].(map[string]any)
			name, _ := v["name"].(string)
			if value["type"] != "function" || seen[description+"\x00"+name] {
				continue
			}
			seen[description+"\x00"+name] = true
			if id := cdpObjectID(value); id != "" {
				found = append(found, id)
			}
		}
	}
	return found, nil
}

func (c *codexServicesWalk) callOn(ctx context.Context, objectID, declaration string) (any, error) {
	result, err := c.command(ctx, "Runtime.callFunctionOn", map[string]any{
		"objectId":            objectID,
		"functionDeclaration": declaration,
		"returnByValue":       true,
		"awaitPromise":        true,
	})
	if err != nil {
		return nil, err
	}
	res, _ := result["result"].(map[string]any)
	return res["value"], nil
}

func cdpEntries(value any) []map[string]any {
	list, _ := value.([]any)
	entries := make([]map[string]any, 0, len(list))
	for _, item := range list {
		if entry, ok := item.(map[string]any); ok {
			entries = append(entries, entry)
		}
	}
	return entries
}
