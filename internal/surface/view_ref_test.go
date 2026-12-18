package surface

import (
	"reflect"
	"testing"
)

func TestVisualizeLinesOutsideCodeAreTakenFromAnAssistantMessage(t *testing.T) {
	text := "Here.\n\nvisualize{\"path\":\"/v/a.html\",\"mode\":\"wide\"}\n\n\n```text\nvisualize{\"path\":\"/v/quoted.html\"}\n```\n  visualize{\"path\":\"/v/b.html\",\"title\":\"B\"}  \nvisualize{\"path\":\"relative.html\"}\nvisualize{not json}"
	found, rest := VisualizeDirectives(TimelineItem{Kind: "message", Role: "assistant", Text: text})
	want := []Visualize{{Path: "/v/a.html", Mode: "wide"}, {Path: "/v/b.html", Title: "B"}}
	if !reflect.DeepEqual(found, want) {
		t.Fatalf("found %+v", found)
	}
	if rest != "Here.\n\n```text\nvisualize{\"path\":\"/v/quoted.html\"}\n```\nvisualize{\"path\":\"relative.html\"}\nvisualize{not json}" {
		t.Fatalf("rest %q", rest)
	}
	if found, _ := VisualizeDirectives(TimelineItem{Kind: "message", Role: "user", Text: text}); found != nil {
		t.Fatalf("a person's message: %+v", found)
	}
	if found, _ := VisualizeDirectives(TimelineItem{Kind: "message", Role: "assistant", Text: text, Truncated: true}); found != nil {
		t.Fatalf("a clipped message, whose shown text must stay the start of its body: %+v", found)
	}
}
