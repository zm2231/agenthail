package surface

import (
	"fmt"
	"strings"
)

func BackgroundOf(tasks []BackgroundTask, source string) *BackgroundTasks {
	if len(tasks) == 0 {
		return nil
	}
	background := &BackgroundTasks{Tasks: tasks, Source: source}
	for _, task := range tasks {
		if task.Ambient {
			continue
		}
		background.Running = true
		if !task.Since.IsZero() && (background.Since.IsZero() || task.Since.Before(background.Since)) {
			background.Since = task.Since
		}
	}
	return background
}

// NothingToStopError is a stop for a session with no turn running. Background
// work goes on regardless, and the error names it.
type NothingToStopError struct {
	Background *BackgroundTasks
}

func (e *NothingToStopError) Error() string {
	if !BackgroundRunning(e.Background) {
		return "Nothing to stop; no turn is running."
	}
	kinds := map[string]int{}
	var order []string
	total := 0
	for _, task := range e.Background.Tasks {
		if task.Ambient {
			continue
		}
		kind := task.Kind
		if kind != BackgroundAgent && kind != BackgroundShell && kind != BackgroundMonitor {
			kind = "task"
		}
		if kinds[kind] == 0 {
			order = append(order, kind)
		}
		kinds[kind]++
		total++
	}
	switch {
	case total == 0:
		return "Nothing to stop; its background work keeps running."
	case len(order) == 1:
		return fmt.Sprintf("Nothing to stop; %s %s running.", countOf(total, "background "+order[0]), keeps(total))
	}
	parts := make([]string, len(order))
	for i, kind := range order {
		parts[i] = countOf(kinds[kind], kind)
	}
	return fmt.Sprintf("Nothing to stop; %s %s running (%s).", countOf(total, "background task"), keeps(total), strings.Join(parts, ", "))
}

func countOf(n int, noun string) string {
	if n == 1 {
		return "1 " + noun
	}
	return fmt.Sprintf("%d %ss", n, noun)
}

func keeps(n int) string {
	if n == 1 {
		return "keeps"
	}
	return "keep"
}
