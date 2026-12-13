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
	codexToolExecutorGroup  = "agenthail-codex-tool-executor"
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
	version := codexDesktopVersion(ctx, conn)
	err := c.adoptAppServices(ctx, conn)
	_, _ = conn.command(context.Background(), "Runtime.releaseObjectGroup", map[string]any{"objectGroup": codexServicesGroup}, time.Second)
	if err == nil {
		return nil
	}
	if !errors.Is(err, errCodexServicesMissing) {
		return fmt.Errorf("find Codex Desktop's app-server service: %w", err)
	}
	return &codexDesktopUnsupportedError{Version: version}
}

const codexToolExecutorPresentJS = `(()=>globalThis.__agenthailCodexToolExecutor===true)()`

const codexAppHostJS = `(()=>{const h=globalThis.__agenthailCodexAppServices;try{return h&&h.exports.appHost}catch{return undefined}})()`

// Cap'n Web's public fields: the app host session exports this window's own services as its main object.
const codexWindowServicesJS = `function(){try{return this.raw.hook.entry.session.exports[0].hook.payload.value}catch{return undefined}}`

const codexToolExecutorFindJS = `function(){try{const x=this&&this.dynamicAppTools,p=x&&Object.getPrototypeOf(x);return p&&typeof p.canCallTool==='function'&&typeof p.callTool==='function'&&typeof p.cancelToolCall==='function'?x:undefined}catch{return undefined}}`

const codexToolExecutorPatchJS = `function(){
  const proto = Object.getPrototypeOf(this);
  const mark = Symbol.for('agenthail.codexToolExecutor');
  if (!Object.prototype.hasOwnProperty.call(proto, mark)) {
    const original = {canCallTool: proto.canCallTool, callTool: proto.callTool, cancelToolCall: proto.cancelToolCall};
    const ours = request => {
      try {
        const params = request && request.params;
        return request.hostId === 'local' && request.callerSource !== 'chatgpt' && !!params && params.namespace === 'agenthail' && typeof params.callId === 'string' && params.callId !== '' && typeof params.threadId === 'string' && params.threadId !== '';
      } catch { return false; }
    };
    const bridge = () => {
      const b = globalThis.__agenthailCodexDesktopRendererV2;
      return b && !b.retired && typeof b.claimToolCall === 'function' ? b : null;
    };
    const owner = request => {
      const b = bridge();
      return b && typeof b.ownsToolCall === 'function' && b.ownsToolCall(request.params) ? b : null;
    };
    proto.canCallTool = function(request) {
      return ours(request) ? Promise.resolve(!!owner(request)) : original.canCallTool.apply(this, arguments);
    };
    proto.callTool = function(request) {
      if (!ours(request)) return original.callTool.apply(this, arguments);
      const b = owner(request);
      return b ? b.claimToolCall(request.params) : Promise.resolve(null);
    };
    proto.cancelToolCall = function(request) {
      if (!ours(request)) return original.cancelToolCall.apply(this, arguments);
      const b = bridge();
      if (b) b.cancelToolCall(request.params);
      return Promise.resolve();
    };
    Object.defineProperty(proto, mark, {value: original});
  }
  Object.defineProperty(globalThis, '__agenthailCodexToolExecutor', {value: true, configurable: true, enumerable: false, writable: true});
  return true;
}`

type codexToolExecutorMissingError struct{ Version string }

func (e *codexToolExecutorMissingError) Error() string {
	return fmt.Sprintf("Codex Desktop %s: its tool executor was not found in the renderer, so Agenthail's tools cannot run in Desktop threads; Agenthail does not support this Codex Desktop build's tools yet", e.Version)
}

// Desktop answers every local dynamic tool call itself and turns an unanswered one into a failure, so Agenthail's are taken in its tool executor.
func (c *Codex) ensureToolExecutor(ctx context.Context, conn *cdpConn) error {
	// Its own connection: a read that times out leaves its connection unusable, and the caller's carries sends.
	search, err := dialCDPTarget(ctx, conn.target)
	if err != nil {
		return fmt.Errorf("find Codex Desktop's tool executor: %w", err)
	}
	defer search.close()
	if present, err := search.evaluate(ctx, codexToolExecutorPresentJS, 2*time.Second); err == nil && present == true {
		return nil
	}
	err = c.patchToolExecutor(ctx, search)
	_, _ = search.command(context.Background(), "Runtime.releaseObjectGroup", map[string]any{"objectGroup": codexToolExecutorGroup}, time.Second)
	if err == nil {
		return nil
	}
	if !errors.Is(err, errCodexServicesMissing) {
		return fmt.Errorf("find Codex Desktop's tool executor: %w", err)
	}
	return &codexToolExecutorMissingError{Version: codexDesktopVersion(ctx, search)}
}

func (c *Codex) patchToolExecutor(ctx context.Context, conn *cdpConn) error {
	walk := &codexServicesWalk{conn: conn, deadline: time.Now().Add(codexServicesWalkTime), group: codexToolExecutorGroup}
	host, err := walk.command(ctx, "Runtime.evaluate", map[string]any{"expression": codexAppHostJS, "objectGroup": walk.group})
	if err != nil {
		return err
	}
	stub, err := walk.properties(ctx, cdpObjectID(host["result"]))
	if err != nil {
		return err
	}
	var target string
	for _, entry := range cdpEntries(stub["internalProperties"]) {
		if entry["name"] == "[[Target]]" {
			target = cdpObjectID(entry["value"])
		}
	}
	services, err := walk.objectOn(ctx, target, codexWindowServicesJS)
	if err != nil {
		return err
	}
	if services == "" {
		return errCodexServicesMissing
	}
	fields, err := walk.properties(ctx, services)
	if err != nil {
		return err
	}
	for _, list := range []string{"privateProperties", "result"} {
		for _, entry := range cdpEntries(fields[list]) {
			executor, err := walk.objectOn(ctx, cdpObjectID(entry["value"]), codexToolExecutorFindJS)
			if err != nil {
				return err
			}
			if executor == "" {
				continue
			}
			patched, err := walk.callOn(ctx, executor, codexToolExecutorPatchJS)
			if err != nil {
				return err
			}
			if patched != true {
				return fmt.Errorf("unexpected result %v", patched)
			}
			return nil
		}
	}
	return errCodexServicesMissing
}

func codexDesktopVersion(ctx context.Context, conn *cdpConn) string {
	if ua, _ := conn.evaluate(ctx, codexDesktopVersionJS, time.Second); ua != nil {
		if match := codexDesktopVersionPattern.FindStringSubmatch(fmt.Sprint(ua)); match != nil {
			return match[1]
		}
	}
	return "this build"
}

type codexDesktopUnsupportedError struct{ Version string }

func (e *codexDesktopUnsupportedError) Error() string {
	return fmt.Sprintf("Codex Desktop %s: its app-server service was not found in the renderer, so Agenthail cannot reach its sessions; Agenthail does not support this Codex Desktop build yet", e.Version)
}

// A command starts only if its whole timeout fits the budget: a timed-out read leaves the connection unusable.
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
	group    string
}

func (w *codexServicesWalk) command(ctx context.Context, method string, params map[string]any) (map[string]any, error) {
	step := min(2*time.Second, codexServicesWalkTime/4)
	if time.Until(w.deadline) < step {
		return nil, errCodexServicesMissing
	}
	return w.conn.command(ctx, method, params, step)
}

func cdpObjectID(value any) string {
	object, _ := value.(map[string]any)
	id, _ := object["objectId"].(string)
	return id
}

func (c *codexServicesWalk) properties(ctx context.Context, objectID string) (map[string]any, error) {
	if objectID == "" {
		return nil, nil
	}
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

func (c *codexServicesWalk) objectOn(ctx context.Context, objectID, declaration string) (string, error) {
	if objectID == "" {
		return "", nil
	}
	result, err := c.command(ctx, "Runtime.callFunctionOn", map[string]any{
		"objectId":            objectID,
		"functionDeclaration": declaration,
		"objectGroup":         c.group,
	})
	if err != nil {
		return "", err
	}
	return cdpObjectID(result["result"]), nil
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
