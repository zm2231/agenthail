package codexsurface

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os/exec"
	"strings"
	"sync"
	"testing"

	"github.com/gorilla/websocket"
	"github.com/zm2231/agenthail/internal/testnode"
)

type fakeObject struct {
	elements []string
	scopes   string
	scope    []fakeScope
	vars     map[string]string
	runtime  bool
	services bool
}

type fakeScope struct {
	description string
	id          string
}

type fakeRenderer struct {
	mu       sync.Mutex
	objects  map[string]*fakeObject
	present  bool
	released []string
	calls    map[string]int
}

func (f *fakeRenderer) serve(t *testing.T) *cdpConn {
	t.Helper()
	upgrader := websocket.Upgrader{}
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		conn, err := upgrader.Upgrade(w, r, nil)
		if err != nil {
			return
		}
		defer conn.Close()
		for {
			var request struct {
				ID     int            `json:"id"`
				Method string         `json:"method"`
				Params map[string]any `json:"params"`
			}
			if conn.ReadJSON(&request) != nil {
				return
			}
			_ = conn.WriteJSON(map[string]any{"id": request.ID, "result": f.answer(request.Method, request.Params)})
		}
	}))
	t.Cleanup(server.Close)
	ws, _, err := websocket.DefaultDialer.Dial("ws"+strings.TrimPrefix(server.URL, "http"), nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = ws.Close() })
	return &cdpConn{ws: ws, next: 1, target: server.URL}
}

func (f *fakeRenderer) answer(method string, params map[string]any) map[string]any {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.calls[method]++
	value := func(v any) map[string]any { return map[string]any{"result": map[string]any{"value": v}} }
	switch method {
	case "Runtime.evaluate":
		expression, _ := params["expression"].(string)
		switch expression {
		case codexServicesPresentJS:
			return value(f.present)
		case codexServicesListenersJS:
			return map[string]any{"result": map[string]any{"type": "object", "objectId": "listeners"}}
		case codexDesktopVersionJS:
			return value("Mozilla/5.0 (Macintosh) Codex Desktop/26.1209.22210 (darwin; arm64)")
		}
	case "Runtime.getProperties":
		id, _ := params["objectId"].(string)
		object := f.objects[id]
		var result []any
		var internal []any
		switch {
		case object == nil:
		case object.elements != nil:
			for index, element := range object.elements {
				result = append(result, map[string]any{"name": fmt.Sprint(index), "value": map[string]any{"type": "function", "objectId": element}})
			}
			result = append(result, map[string]any{"name": "length", "value": map[string]any{"type": "number"}})
		case object.scopes != "":
			internal = append(internal, map[string]any{"name": "[[Scopes]]", "value": map[string]any{"objectId": object.scopes}})
		case object.scope != nil:
			for index, scope := range object.scope {
				result = append(result, map[string]any{"name": fmt.Sprint(index), "value": map[string]any{"description": scope.description, "objectId": scope.id}})
			}
		case object.vars != nil:
			for name, fn := range object.vars {
				result = append(result, map[string]any{"name": name, "value": map[string]any{"type": "function", "objectId": fn}})
			}
			result = append(result, map[string]any{"name": "count", "value": map[string]any{"type": "number"}})
		}
		return map[string]any{"result": result, "internalProperties": internal}
	case "Runtime.callFunctionOn":
		id, _ := params["objectId"].(string)
		object := f.objects[id]
		switch params["functionDeclaration"] {
		case codexModuleRuntimeTestJS:
			return value(object != nil && object.runtime)
		case codexServicesAdoptJS:
			if object != nil && object.services {
				f.present = true
			}
			return value(f.present)
		}
	case "Runtime.releaseObjectGroup":
		group, _ := params["objectGroup"].(string)
		f.released = append(f.released, group)
	}
	return map[string]any{}
}

func rendererGraph(services bool) *fakeRenderer {
	return &fakeRenderer{calls: map[string]int{}, objects: map[string]*fakeObject{
		"listeners":       {elements: []string{"listener", "global-only"}},
		"listener":        {scopes: "listener-scopes"},
		"global-only":     {scopes: "global-scopes"},
		"global-scope":    {vars: map[string]string{"decoy": "runtime"}},
		"global-scopes":   {scope: []fakeScope{{"Global", "global-scope"}}},
		"listener-scopes": {scope: []fakeScope{{"Closure (TL6G)", "closure"}, {"Global", "global-scope"}}},
		"closure":         {vars: map[string]string{"helper": "helper", "again": "helper"}},
		"helper":          {scopes: "helper-scopes"},
		"helper-scopes":   {scope: []fakeScope{{"Closure (izap)", "module"}}},
		"module":          {vars: map[string]string{"n": "runtime"}},
		"runtime":         {runtime: true, services: services},
	}}
}

func TestCodexAppServicesFoundThroughListenerClosures(t *testing.T) {
	renderer := rendererGraph(true)
	conn := renderer.serve(t)
	if err := (&Codex{}).ensureAppServices(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	if !renderer.present {
		t.Fatal("services were not adopted")
	}
	if got := renderer.released; len(got) != 1 || got[0] != codexServicesGroup {
		t.Fatalf("released %v, want the walk's object group", got)
	}
	walked := renderer.calls["Runtime.callFunctionOn"]
	if err := (&Codex{}).ensureAppServices(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	if renderer.calls["Runtime.callFunctionOn"] != walked {
		t.Fatal("a page that still holds the services was walked again")
	}
	renderer.present = false
	if err := (&Codex{}).ensureAppServices(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	if renderer.calls["Runtime.callFunctionOn"] == walked {
		t.Fatal("a reloaded page that lost the services was not walked again")
	}
}

func TestCodexAppServicesMissingNamesTheDesktopBuild(t *testing.T) {
	renderer := rendererGraph(false)
	err := (&Codex{}).ensureAppServices(context.Background(), renderer.serve(t))
	var unsupported *codexDesktopUnsupportedError
	if !errors.As(err, &unsupported) || unsupported.Version != "26.1209.22210" {
		t.Fatalf("err = %v, want the unsupported build named", err)
	}
	if !strings.Contains(err.Error(), "does not support this Codex Desktop build") {
		t.Fatalf("err = %v", err)
	}
}

func TestCodexAppServicesWalkStopsAtItsVisitCap(t *testing.T) {
	renderer := &fakeRenderer{calls: map[string]int{}, objects: map[string]*fakeObject{"listeners": {elements: []string{"f0"}}}}
	for i := 0; i < codexServicesWalkVisits+10; i++ {
		renderer.objects[fmt.Sprintf("f%d", i)] = &fakeObject{scopes: fmt.Sprintf("s%d", i)}
		renderer.objects[fmt.Sprintf("s%d", i)] = &fakeObject{scope: []fakeScope{{fmt.Sprintf("Closure (%d)", i), fmt.Sprintf("v%d", i)}}}
		renderer.objects[fmt.Sprintf("v%d", i)] = &fakeObject{vars: map[string]string{"next": fmt.Sprintf("f%d", i+1)}}
	}
	err := (&Codex{}).ensureAppServices(context.Background(), renderer.serve(t))
	var unsupported *codexDesktopUnsupportedError
	if !errors.As(err, &unsupported) {
		t.Fatalf("err = %v, want unsupported after the cap", err)
	}
	if got := renderer.calls["Runtime.callFunctionOn"]; got != codexServicesWalkVisits {
		t.Fatalf("checked %d functions, want the cap %d", got, codexServicesWalkVisits)
	}
}

func TestCodexAppServicesAdoptionReadsOnlyInitializedModules(t *testing.T) {
	node := testnode.Path(t)
	programs, err := json.Marshal(map[string]string{"runtime": codexModuleRuntimeTestJS, "adopt": codexServicesAdoptJS, "present": codexServicesPresentJS, "hook": codexHookJS})
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(node, "-e", `
const assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs');
const programs=JSON.parse(fs.readFileSync(0,'utf8'));
const context=vm.createContext({window:{addEventListener(){}},setTimeout,clearTimeout});
const fn=src=>vm.runInContext('('+src+')',context);
const runtimeTest=fn(programs.runtime),adopt=fn(programs.adopt);
let required=0;
const rt=function(){required++};
Object.assign(rt,{d(){},o(){},m:{GaA7(){},other(){}},c:{}});
assert.equal(runtimeTest.call(rt),true);
assert.equal(runtimeTest.call(function(){}),false);
assert.equal(adopt.call(rt),false);
assert.equal(vm.runInContext(programs.present,context),false);
assert.equal(vm.runInContext(programs.hook,context),'no-app-services');
const throwing={};Object.defineProperty(throwing,'broken',{enumerable:true,get(){throw Error('tdz')}});
rt.c.broken={exports:throwing};
rt.c.near={exports:{appServices:{appServer:{request(){}}}}};
const live={appServices:{appServerManagers:{},appServer:{request(){},respond(){}}}};
rt.c.GaA7={exports:live};
assert.equal(adopt.call(rt),true);
assert.equal(required,0);
assert.equal(Object.keys(context).includes('__agenthailCodexAppServices'),false);
assert.equal(vm.runInContext(programs.present,context),true);
live.appServices={appServerManagers:{},appServer:{request(){},respond(){}}};
assert.equal(vm.runInContext(programs.present,context),true);
assert.equal(vm.runInContext(programs.hook,context),'hooked');
`)
	cmd.Stdin = bytes.NewReader(programs)
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%v\n%s", err, output)
	}
}

func TestCodexDesktopBridgeTakesAnInlineReply(t *testing.T) {
	node := testnode.Path(t)
	programs, err := json.Marshal(map[string]string{"hook": codexHookJS})
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(node, "-e", `
const assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs');
const programs=JSON.parse(fs.readFileSync(0,'utf8')),listeners=[];
let mode='inline';
const appServer={request:async m=>{
  if(mode==='inline')return {type:'mcp-response',hostId:'local',message:{id:m.request.id,error:{code:-32000,message:'Desktop app server request failed'}}};
  if(mode==='throw')throw Error('stub disposed');
  setTimeout(()=>listeners[0]({data:{type:'mcp-response',hostId:'local',message:{id:m.request.id,result:{data:['t1']}}}}),0);
},respond:async()=>{}};
const context=vm.createContext({window:{addEventListener:(name,f)=>listeners.push(f)},__agenthailCodexAppServices:{exports:{appServices:{appServer}},name:'appServices'},setTimeout,clearTimeout});
assert.equal(vm.runInContext(programs.hook,context),'hooked');
const bridge=context.__agenthailCodexDesktopRendererV2;
bridge.hosts.local={hostId:'local',state:'connected',fatal:null};
(async()=>{
  const inline=await bridge.request('thread/loaded/list',{},5000);
  assert.equal(inline.error.message,'Desktop app server request failed');
  mode='throw';
  const thrown=await bridge.request('thread/loaded/list',{},5000);
  assert.equal(JSON.stringify(thrown.error),JSON.stringify({code:'write_failed',message:'stub disposed'}));
  mode='event';
  const evented=await bridge.request('thread/loaded/list',{},5000);
  assert.equal(JSON.stringify(evented.result.data),'["t1"]');
  assert.equal(bridge.pending.size,0);
})().catch(error=>{console.error(error);process.exit(1)});
`)
	cmd.Stdin = bytes.NewReader(programs)
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%v\n%s", err, output)
	}
}
