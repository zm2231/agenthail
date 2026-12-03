package daemon

import (
	"bytes"
	"encoding/json"
	"log"
	"net/http"
	"net/http/httptest"
	"net/url"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/daemon/usage"
	"github.com/zm2231/agenthail/internal/proxyacct/proxyaccttest"
)

const preferFiles = `{"files":[
 {"name":"claude-ops.json","provider":"claude","email":"ops@example.com","status":"active","quota_preference":10},
 {"name":"claude-lead.json","provider":"claude","email":"lead@example.com","status":"active","quota_preference":10},
 {"name":"claude-spare.json","provider":"claude","email":"spare@example.com","status":"active","quota_preference":0},
 {"name":"claude-old.json","provider":"claude","email":"old@example.com","disabled":true,"quota_preference":10},
 {"name":"codex-ops.json","provider":"codex","email":"ops@example.com","status":"active","quota_preference":10}]}`

func newPreferFixture(t *testing.T) (proxyUsageFixture, string) {
	f := newProxyUsageFixture(t, "file")
	f.proxy.Files.Store(preferFiles)
	read, _ := f.usage(t)
	for _, set := range read.Sets {
		if set.Provider == "proxy" && set.Proxy != nil {
			return f, set.Proxy.ID
		}
	}
	t.Fatal("no proxy set")
	return f, ""
}

func (f proxyUsageFixture) plan(t *testing.T, proxy, account, set string, now bool) usage.PreferPlan {
	t.Helper()
	var plan usage.PreferPlan
	query := url.Values{"proxy": {proxy}, "account": {account}, "set": {set}}
	if now {
		query.Set("now", "true")
	}
	f.get(t, "/api/v1/proxies/prefer?"+query.Encode(), &plan)
	return plan
}

func (f proxyUsageFixture) prefer(t *testing.T, request usage.PreferRequest) (int, string) {
	t.Helper()
	body, _ := json.Marshal(request)
	post := httptest.NewRequest(http.MethodPost, "/api/v1/proxies/prefer", bytes.NewReader(body))
	post.Header.Set("Authorization", "Bearer secret")
	post.Header.Set("Content-Type", "application/json")
	response := httptest.NewRecorder()
	f.daemon.dashboardHandler(&dashboardServer{token: "secret"}).ServeHTTP(response, post)
	return response.Code, response.Body.String()
}

func TestTheToggleChangesOnlyItsOwnAccount(t *testing.T) {
	f, proxy := newPreferFixture(t)
	plan := f.plan(t, proxy, "claude-spare.json", usage.PreferOn, false)
	if len(plan.Changes) != 1 || plan.Changes[0] != (usage.PreferChange{ID: "claude-spare.json", Label: "spare@example.com", Provider: "claude", Before: 0, After: 10}) || len(plan.Release) != 0 || plan.Confirm != "Prefer spare@example.com" {
		t.Fatalf("plan=%+v", plan)
	}
	if len(plan.Hosts) != 1 || !slices.Contains(plan.Hosts[0].Roots, f.team) {
		t.Fatalf("the plan names the roots through the proxy: %+v", plan.Hosts)
	}
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-spare.json", Set: usage.PreferOn, PlanID: plan.PlanID})
	if code != http.StatusOK || !strings.Contains(body, "spare@example.com set to 10") {
		t.Fatalf("%d %s", code, body)
	}
	if writes := f.proxy.Writes(); len(writes) != 1 || writes[0] != `fields {"name":"claude-spare.json","quota_preference":10}` {
		t.Fatalf("one write, to that account only: %q", writes)
	}
	read, _ := f.usage(t)
	for _, set := range read.Sets {
		for _, account := range set.Accounts {
			if account.ID == "claude-spare.json" && (account.Preference != 10 || account.SetOn != f.daemon.localHost().Name || account.SetAt.IsZero()) {
				t.Fatalf("the cache is refreshed and the change is credited: %+v", account)
			}
			if account.ID == "claude-ops.json" && account.SetOn != "" {
				t.Fatalf("an account Agenthail did not change is not credited: %+v", account)
			}
		}
	}
}

func TestPreferOnlyNamesEveryAccountItTurnsOffAndWritesTheChosenFirst(t *testing.T) {
	f, proxy := newPreferFixture(t)
	plan := f.plan(t, proxy, "claude-spare.json", usage.PreferOnly, true)
	ids := []string{}
	for _, change := range plan.Changes {
		ids = append(ids, change.ID)
	}
	if !slices.Equal(ids, []string{"claude-spare.json", "claude-lead.json", "claude-ops.json"}) {
		t.Fatalf("the disabled and Codex accounts are not touched: %+v", plan.Changes)
	}
	if len(plan.Release) != 2 || plan.Confirm != "Prefer only spare@example.com (turns off lead@example.com, ops@example.com)" || len(plan.Warnings) == 0 {
		t.Fatalf("plan=%+v", plan)
	}
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-spare.json", Set: usage.PreferOnly, Now: true, PlanID: plan.PlanID})
	if code != http.StatusOK {
		t.Fatalf("%d %s", code, body)
	}
	want := []string{
		`fields {"name":"claude-spare.json","quota_preference":10}`,
		`fields {"name":"claude-lead.json","quota_preference":0}`,
		`fields {"name":"claude-ops.json","quota_preference":0}`,
		`release {"name":"claude-lead.json"}`,
		`release {"name":"claude-ops.json"}`,
	}
	if writes := f.proxy.Writes(); !slices.Equal(writes, want) {
		t.Fatalf("writes=%q", writes)
	}
}

func TestPreferOnlyReleasesOnlyTheAccountsItTurnsOff(t *testing.T) {
	f, proxy := newPreferFixture(t)
	plan := f.plan(t, proxy, "claude-ops.json", usage.PreferOnly, true)
	if len(plan.Changes) != 1 || plan.Changes[0].ID != "claude-lead.json" || len(plan.Release) != 1 || plan.Release[0].ID != "claude-lead.json" {
		t.Fatalf("spare is already not preferred, so its sessions stay: %+v", plan)
	}
}

func TestAPlanThatWentStaleWritesNothing(t *testing.T) {
	f, proxy := newPreferFixture(t)
	plan := f.plan(t, proxy, "claude-spare.json", usage.PreferOn, false)
	f.proxy.Files.Store(strings.Replace(preferFiles, `"lead@example.com","status":"active","quota_preference":10`, `"lead@example.com","status":"active","quota_preference":0`, 1))
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-spare.json", Set: usage.PreferOn, PlanID: plan.PlanID})
	if code != http.StatusConflict || !strings.Contains(body, "plan_stale") || len(f.proxy.Writes()) != 0 {
		t.Fatalf("%d %s writes=%q", code, body, f.proxy.Writes())
	}
}

func TestAFailedStepStopsAndSaysWhatChanged(t *testing.T) {
	f, proxy := newPreferFixture(t)
	f.proxy.FailWrite.Store(`claude-lead.json 500 {"error":"failed to persist auth file"}`)
	plan := f.plan(t, proxy, "claude-spare.json", usage.PreferOnly, false)
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-spare.json", Set: usage.PreferOnly, PlanID: plan.PlanID})
	if code != http.StatusBadGateway || !strings.Contains(body, "spare@example.com set to 10; lead@example.com not changed: ") || !strings.Contains(body, "failed to persist auth file") || !strings.Contains(body, "ops@example.com not changed. Run it again to finish.") {
		t.Fatalf("%d %s", code, body)
	}
	if writes := f.proxy.Writes(); len(writes) != 2 {
		t.Fatalf("the sequence stops at the failure and nothing is rolled back: %q", writes)
	}
}

func TestAProxyErrorEchoingTheKeyStaysOutOfTheAnswerAndTheLog(t *testing.T) {
	f, proxy := newPreferFixture(t)
	var logged bytes.Buffer
	f.daemon.log = log.New(&logged, "", 0)
	f.proxy.FailWrite.Store(`claude-spare.json 500 {"error":"rejected Bearer ` + proxyaccttest.Key + `"}`)
	plan := f.plan(t, proxy, "claude-spare.json", usage.PreferOn, false)
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-spare.json", Set: usage.PreferOn, PlanID: plan.PlanID})
	if code != http.StatusBadGateway || strings.Contains(body, proxyaccttest.Key) || !strings.Contains(body, "Bearer [key]") {
		t.Fatalf("%d %s", code, body)
	}
	if logged.Len() == 0 || strings.Contains(logged.String(), proxyaccttest.Key) {
		t.Fatalf("log: %q", logged.String())
	}
}

func TestAReadOnlyKeyIsNamedAndNeverPrinted(t *testing.T) {
	f, proxy := newPreferFixture(t)
	f.proxy.FailWrite.Store(`claude-spare.json 403 {"error":"read-only management key"}`)
	plan := f.plan(t, proxy, "claude-spare.json", usage.PreferOn, false)
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-spare.json", Set: usage.PreferOn, PlanID: plan.PlanID})
	if code != http.StatusBadGateway || !strings.Contains(body, "can read the shared proxy but not change it") || strings.Contains(body, proxyaccttest.Key) {
		t.Fatalf("%d %s", code, body)
	}
	read, _ := f.usage(t)
	for _, set := range read.Sets {
		if set.Provider == "proxy" && set.ProxyProblem != "" {
			t.Fatalf("a read-only refusal does not stop reads: %+v", set)
		}
	}
}

func TestAPreviewNeedsTheSettingsScopeAndAWriteNeedsAPlan(t *testing.T) {
	f, proxy := newPreferFixture(t)
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-spare.json", Set: usage.PreferOn})
	if code != http.StatusBadRequest || !strings.Contains(body, "plan_required") {
		t.Fatalf("%d %s", code, body)
	}
	request := httptest.NewRequest(http.MethodGet, "/api/v1/proxies/prefer?forwarded=1&proxy="+url.QueryEscape(proxy), nil)
	response := httptest.NewRecorder()
	f.daemon.dashboardHandler(&dashboardServer{token: "secret"}).ServeHTTP(response, request)
	if response.Code != http.StatusUnauthorized {
		t.Fatalf("a forwarded request needs a host token: %d", response.Code)
	}
	if code, body := f.prefer(t, usage.PreferRequest{Proxy: "http://elsewhere:1", Account: "x", Set: usage.PreferOn, PlanID: "x"}); code != http.StatusNotFound || !strings.Contains(body, "no_proxy") {
		t.Fatalf("%d %s", code, body)
	}
	if len(f.proxy.Writes()) != 0 {
		t.Fatal(f.proxy.Writes())
	}
}

func TestPreferredMarksTheTopOfEachProvider(t *testing.T) {
	f, _ := newPreferFixture(t)
	body, _ := f.usage(t)
	marked := map[string]bool{}
	for _, set := range body.Sets {
		for _, account := range set.Accounts {
			marked[account.ID] = account.Preferred
		}
	}
	if !marked["claude-ops.json"] || !marked["claude-lead.json"] || marked["claude-spare.json"] || marked["claude-old.json"] || marked["codex-ops.json"] {
		t.Fatalf("two preferred Claude accounts are both marked; a lone Codex account is not: %v", marked)
	}
}

func TestDisableBlocksOneAccountAndEnableTakesItBack(t *testing.T) {
	f, proxy := newPreferFixture(t)
	status := func() string {
		read, _ := f.usage(t)
		for _, set := range read.Sets {
			for _, account := range set.Accounts {
				if account.ID == "claude-lead.json" {
					return account.Status
				}
			}
		}
		t.Fatal("no lead account")
		return ""
	}
	plan := f.plan(t, proxy, "claude-lead.json", usage.Disable, false)
	if plan.Status == nil || *plan.Status != (usage.StatusChange{ID: "claude-lead.json", Label: "lead@example.com", Disabled: true}) || len(plan.Changes) != 0 || plan.Confirm != "Disable lead@example.com" {
		t.Fatalf("plan=%+v", plan)
	}
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-lead.json", Set: usage.Disable, PlanID: plan.PlanID})
	if code != http.StatusOK || !strings.Contains(body, "lead@example.com disabled") {
		t.Fatalf("%d %s", code, body)
	}
	if writes := f.proxy.Writes(); !slices.Equal(writes, []string{`status {"disabled":true,"name":"claude-lead.json"}`}) {
		t.Fatalf("writes=%q", writes)
	}
	if got := status(); got != "disabled" {
		t.Fatalf("the usage read shows the account disabled: %q", got)
	}
	if again := f.plan(t, proxy, "claude-lead.json", usage.Disable, false); again.Nothing != "lead@example.com is already disabled." || again.Status != nil {
		t.Fatalf("again=%+v", again)
	}
	plan = f.plan(t, proxy, "claude-lead.json", usage.Enable, false)
	code, body = f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-lead.json", Set: usage.Enable, PlanID: plan.PlanID})
	if code != http.StatusOK || !strings.Contains(body, "lead@example.com enabled") || status() != "active" {
		t.Fatalf("%d %s status=%q", code, body, status())
	}
}

func TestADisablePlanGoesStaleWhenAnotherAccountIsDisabled(t *testing.T) {
	f, proxy := newPreferFixture(t)
	plan := f.plan(t, proxy, "claude-lead.json", usage.Disable, false)
	f.proxy.Files.Store(strings.Replace(preferFiles, `"spare@example.com","status":"active"`, `"spare@example.com","disabled":true,"status":"active"`, 1))
	code, body := f.prefer(t, usage.PreferRequest{Proxy: proxy, Account: "claude-lead.json", Set: usage.Disable, PlanID: plan.PlanID})
	if code != http.StatusConflict || !strings.Contains(body, "plan_stale") || len(f.proxy.Writes()) != 0 {
		t.Fatalf("%d %s writes=%q", code, body, f.proxy.Writes())
	}
}
