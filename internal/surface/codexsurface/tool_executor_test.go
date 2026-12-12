package codexsurface

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/testnode"
	"github.com/zm2231/agenthail/internal/voice"
)

func TestCodexToolExecutorHandsAgenthailCallsToTheBridge(t *testing.T) {
	node := testnode.Path(t)
	programs, err := json.Marshal(map[string]string{"hook": codexHookJS, "patch": codexToolExecutorPatchJS, "present": codexToolExecutorPresentJS, "find": codexToolExecutorFindJS, "services": codexWindowServicesJS, "events": codexEventsJS(0), "cursor": codexVoiceCursorJS("t0"), "cursor1": codexVoiceCursorJS("t1")})
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(node, "-e", `
const assert=require('node:assert/strict'),vm=require('node:vm'),fs=require('node:fs');
const programs=JSON.parse(fs.readFileSync(0,'utf8'));
const responded=[],desktop=[];
const appServer={request:async()=>({}),respond:async m=>{responded.push(m)}};
const context=vm.createContext({window:{addEventListener(){}},__agenthailCodexAppServices:{exports:{appServices:{appServer}},name:'appServices'},setTimeout,clearTimeout,BroadcastChannel});
class Executor{
  discover(){return 'discovered'}
  async canCallTool(r){desktop.push(['can',r.params.namespace]);return true}
  async callTool(r){desktop.push(['call',r.params.namespace]);return {success:false,contentItems:[{type:'inputText',text:'Unsupported dynamic tool namespace: '+r.params.namespace}]}}
  async cancelToolCall(r){desktop.push(['cancel',r.params.namespace])}
}
const executor=new Executor(),decoy={};
const original=Executor.prototype.callTool;
const fn=src=>vm.runInContext('('+src+')',context);
const patch=fn(programs.patch),find=fn(programs.find);
const services=fn(programs.services);
const windowServices={dynamicAppTools:executor};
assert.equal(services.call({raw:{hook:{entry:{session:{exports:[{hook:{payload:{value:windowServices}}}]}}}}}),windowServices);
assert.equal(services.call(function(){}),undefined);
assert.equal(find.call(windowServices),executor);
assert.equal(find.call({dynamicAppTools:decoy}),undefined);
assert.equal(find.call(undefined),undefined);
assert.equal(vm.runInContext(programs.present,context),false);
assert.equal(vm.runInContext(programs.hook,context),'hooked');
assert.equal(patch.call(executor),true);
const wrapped=Executor.prototype.callTool;
assert.equal(patch.call(executor),true);
assert.equal(Executor.prototype.callTool,wrapped);
assert.notEqual(wrapped,original);
assert.equal(vm.runInContext(programs.present,context),true);
const call=(callId,extra={})=>({hostId:'local',callerSource:'codex',transport:'dynamic',params:{threadId:'t1',turnId:'u1',callId,namespace:'agenthail',tool:'voice_transfer',arguments:{project:'p'}},...extra});
const events=()=>JSON.parse(vm.runInContext(programs.events,context)).events;
(async()=>{
  assert.equal(await executor.canCallTool({hostId:'local',params:{namespace:'codex_app',threadId:'t1',callId:'x'}}),true);
  const other=await executor.callTool({hostId:'local',params:{namespace:'codex_app',threadId:'t1',callId:'x'}});
  assert.match(other.contentItems[0].text,/codex_app/);
  await executor.callTool(call('remote',{hostId:'ssh:box'}));
  await executor.callTool(call('chatgpt',{callerSource:'chatgpt'}));
  assert.equal(JSON.stringify(desktop),JSON.stringify([['can','codex_app'],['call','codex_app'],['call','agenthail'],['call','agenthail']]));
  assert.equal(executor.discover(),'discovered');

  const bridge=context.__agenthailCodexDesktopRendererV2;
  assert.equal(await executor.canCallTool(call('c0')),false);
  vm.runInContext(programs.cursor,context);
  assert.equal(await executor.canCallTool(call('c0')),false);
  vm.runInContext(programs.cursor1,context);
  assert.equal(await executor.canCallTool(call('c0')),true);
  bridge.voiceThreads.clear();
  assert.equal(await executor.callTool(call('c0')),null);
  assert.equal(events().filter(e=>e.method==='item/tool/call').length,0);
  await bridge.voiceEvents(0,'t1',0);
  assert.equal(await executor.canCallTool(call('c1')),true);
  assert.equal(await executor.canCallTool({...call('c1'),params:{...call('c1').params,threadId:'other'}}),false);
  const answer=executor.callTool(call('c1'));
  const seen=events().filter(e=>e.method==='item/tool/call');
  assert.equal(seen.length,1);
  assert.equal(seen[0].params.requestId,'c1');
  assert.equal(seen[0].params.tool,'voice_transfer');
  assert.equal(bridge.voiceBatch(0,'t1').events.length,1);
  await assert.rejects(bridge.respondDynamicToolCall('c1','t2',true,'x'),/thread does not match/);
  await bridge.respondDynamicToolCall('c1','t1',true,'Voice transferred to p.');
  assert.equal(JSON.stringify(await answer),JSON.stringify({success:true,contentItems:[{type:'inputText',text:'Voice transferred to p.'}]}));
  assert.equal(responded.length,0);
  await assert.rejects(bridge.respondDynamicToolCall('c1','t1',true,'again'),/no longer available/);

  const carried=executor.callTool(call('c2'));
  bridge.abi='older';
  assert.equal(vm.runInContext(programs.hook,context),'hooked');
  const next=context.__agenthailCodexDesktopRendererV2;
  assert.notEqual(next,bridge);
  await next.respondDynamicToolCall('c2','t1',false,'no such session');
  assert.equal(JSON.stringify(await carried),JSON.stringify({success:false,contentItems:[{type:'inputText',text:'no such session'}]}));

  const cancelled=executor.callTool(call('c3'));
  await executor.cancelToolCall(call('c3'));
  assert.equal(await cancelled,null);
  assert.equal(desktop.filter(d=>d[0]==='cancel').length,0);

  assert.equal(next.voiceBatch(0,'t1').events.some(e=>e.params.requestId==='c3'),false);
  next.toolCallTimeoutMs=20;
  const late=await executor.callTool(call('c4'));
  assert.equal(late.success,false);
  assert.match(late.contentItems[0].text,/did not answer/);
  assert.equal(next.toolCalls.size,0);
  assert.equal(next.voiceBatch(0,'t1').events.some(e=>e.params.requestId==='c4'),false);
  await assert.rejects(next.respondDynamicToolCall('c4','t1',true,'late'),/no longer available/);
  next.toolCallTimeoutMs=60000;
  const stale=executor.callTool(call('c6'));
  next.toolCalls.get('c6').settle(null);
  await stale;
  next.abi='older';
  assert.equal(vm.runInContext(programs.hook,context),'hooked');
  assert.equal(context.__agenthailCodexDesktopRendererV2.toolRequests.has('c6'),false);
  const third=context.__agenthailCodexDesktopRendererV2;

  const peer=new BroadcastChannel('agenthail-codex-voice');
  peer.postMessage({threadId:'t1',owner:'another-window'});
  await new Promise(r=>setTimeout(r,50));
  assert.equal(await executor.canCallTool(call('c7')),false);
  const heard=new Promise(r=>{peer.onmessage=e=>r(e.data)});
  await third.voiceEvents(0,'t1',0);
  assert.equal((await heard).threadId,'t1');
  assert.equal(await executor.canCallTool(call('c7')),true);
  peer.close();
  third.retired=true;
  assert.equal(await executor.canCallTool(call('c5')),false);
  assert.equal(await executor.callTool(call('c5')),null);
  third.voiceChannel.close();
})().then(()=>process.exit(0),error=>{console.error(error);process.exit(1)});
`)
	cmd.Stdin = bytes.NewReader(programs)
	if output, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%v\n%s", err, output)
	}
}

func executorRenderer(found bool) *fakeRenderer {
	renderer := rendererGraph(true)
	renderer.executor = found
	return renderer
}

func (f *fakeRenderer) patched() bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.executorPatched
}

func waitForExecutorIdle(t *testing.T, codex *Codex, target string) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		codex.bridgeMu.Lock()
		state := codex.bridgeTargets[target]
		busy := state != nil && state.executorBusy
		codex.bridgeMu.Unlock()
		if !busy {
			return
		}
		time.Sleep(5 * time.Millisecond)
	}
	t.Fatal("the executor install never finished")
}

func TestCodexDesktopHookInstallsTheToolExecutorOnce(t *testing.T) {
	renderer := executorRenderer(true)
	conn := renderer.serve(t)
	codex := &Codex{}
	if err := codex.ensureDesktopHook(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	waitForExecutorIdle(t, codex, conn.target)
	if !renderer.patched() {
		t.Fatal("the tool executor was not patched")
	}
	if err := codex.desktopToolExecutor(context.Background(), conn); err != nil {
		t.Fatalf("executor err = %v", err)
	}
	searched := renderer.count("Runtime.getProperties")
	if err := codex.ensureDesktopHook(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	waitForExecutorIdle(t, codex, conn.target)
	if renderer.count("Runtime.getProperties") != searched {
		t.Fatal("a page that still holds the patch was searched again")
	}
	renderer.mu.Lock()
	released := append([]string(nil), renderer.released...)
	renderer.mu.Unlock()
	if !strings.Contains(strings.Join(released, ","), codexToolExecutorGroup) {
		t.Fatalf("released %v, want the executor search's object group", released)
	}
}

func TestCodexDesktopDialDoesNotWaitForTheExecutorSearch(t *testing.T) {
	renderer := executorRenderer(true)
	conn := renderer.serve(t)
	codex := &Codex{}
	if err := codex.ensureAppServices(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	renderer.mu.Lock()
	renderer.delay = 300 * time.Millisecond
	renderer.mu.Unlock()
	started := time.Now()
	if err := codex.ensureDesktopHook(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	if took := time.Since(started); took > 250*time.Millisecond {
		t.Fatalf("the dial waited %s for the executor search", took)
	}
	waitForExecutorIdle(t, codex, conn.target)
	if !renderer.patched() {
		t.Fatal("the background search never patched the executor")
	}
}

func TestCodexToolExecutorMissDoesNotBlockTheBridgeAndNamesTheBuild(t *testing.T) {
	renderer := executorRenderer(false)
	conn := renderer.serve(t)
	codex := &Codex{}
	if err := codex.ensureDesktopHook(context.Background(), conn); err != nil {
		t.Fatalf("a missing tool executor blocked the bridge: %v", err)
	}
	waitForExecutorIdle(t, codex, conn.target)
	err := codex.desktopToolExecutor(context.Background(), conn)
	var missing *codexToolExecutorMissingError
	if !errors.As(err, &missing) || missing.Version != "26.1209.22210" {
		t.Fatalf("err = %v, want the build named", err)
	}
	searched := renderer.count("Runtime.getProperties")
	if err := codex.ensureDesktopHook(context.Background(), conn); err != nil {
		t.Fatal(err)
	}
	waitForExecutorIdle(t, codex, conn.target)
	if renderer.count("Runtime.getProperties") != searched {
		t.Fatal("a target whose executor was just missed was searched again")
	}
}

func TestADesktopVoiceCallStaysInTheWindowItStartedIn(t *testing.T) {
	first, second := executorRenderer(true), executorRenderer(true)
	firstConn, secondConn := first.serve(t), second.serve(t)
	v := &CodexVoice{Codex: &Codex{desktopURL: firstConn.target}, windows: map[string]string{"operator": secondConn.target}}
	batch, err := v.Poll(context.Background(), voice.Cursor{Source: secondConn.target}, "operator", 0)
	if err != nil {
		t.Fatal(err)
	}
	if batch.Lost || batch.Cursor.Source != secondConn.target {
		t.Fatalf("batch = %+v, want the call's own window", batch)
	}
	if err := v.RespondDynamicToolCall(context.Background(), "c1", "operator", true, "done"); err != nil {
		t.Fatal(err)
	}
	first.mu.Lock()
	firstCalls := first.voiceCalls
	first.mu.Unlock()
	second.mu.Lock()
	secondCalls := second.voiceCalls
	second.mu.Unlock()
	if firstCalls != 0 || secondCalls != 2 {
		t.Fatalf("voice calls: first window %d, second %d; want all in the second", firstCalls, secondCalls)
	}
}
