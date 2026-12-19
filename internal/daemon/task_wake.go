package daemon

import (
	"encoding/json"
	"fmt"
	"net/http"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type taskRequestRead struct {
	waitingID string
	reader    string
}

const (
	taskEventSettled     = "task.settled"
	taskEventRequest     = "task.request"
	taskEventGoalStopped = "task.goal_stopped"
)

func taskWakeKey(id int64) string {
	return fmt.Sprintf("task-settled-%d", id)
}

// deliverTaskWakes runs every observer pass, so a settlement from any path, or
// one the daemon stopped right after, still gets its notice. The delivery key
// keeps it to one.
func (d *Daemon) deliverTaskWakes() {
	tasks, err := d.Registry.TasksToWake()
	if err != nil {
		d.log.Printf("tasks to wake: %s", err)
		return
	}
	for _, task := range tasks {
		if err := d.wakeTaskParent(task); err != nil {
			d.log.Printf("wake the parent of task %d: %s", task.ID, err)
		}
	}
}

func (d *Daemon) wakeTaskParent(task registry.Task) error {
	if _, err := d.Registry.Session(task.Child); err != nil {
		return err
	}
	d.taskNoticeMu.Lock()
	defer d.taskNoticeMu.Unlock()
	current, found, err := d.Registry.TaskForChild(task.Child)
	if err != nil || !found || !current.Wake || d.heldTaskNotices[current.Parent] > 0 {
		return err
	}
	message := fmt.Sprintf("[agenthail] %s's task is %s.\nIt is task %d. Read it with agenthail_result {taskId: %d}; its session is %s.", d.resolveDisplay(task.Child), task.State, task.ID, task.ID, d.answerTarget(task.Child))
	if _, err := d.sendNotice(noticeRecipient{sessionID: task.Parent, role: "spawner"}, message, taskWakeKey(task.ID)); err != nil {
		return err
	}
	return d.Registry.ClearTaskWake(task.ID)
}

// clearTaskWake is the parent having read the result: a notice not yet delivered has nothing to add.
func (d *Daemon) clearTaskWake(id int64) error {
	d.taskNoticeMu.Lock()
	defer d.taskNoticeMu.Unlock()
	if err := d.Registry.ClearTaskWake(id); err != nil {
		return err
	}
	_, err := d.Registry.CancelPendingByKey(taskWakeKey(id))
	return err
}

// A wait wakes as soon as a request is published, usually before the announcer has queued its notice.
func (d *Daemon) noteWaitReadRequest(child, reader string, waiting surface.Waiting) {
	d.taskNoticeMu.Lock()
	defer d.taskNoticeMu.Unlock()
	if d.taskRequestsRead == nil {
		d.taskRequestsRead = map[string]taskRequestRead{}
	}
	d.taskRequestsRead[child] = taskRequestRead{waitingID: waiting.ID, reader: reader}
	if _, err := d.Registry.CancelPendingByKey(askNoticeKey(waiting.ID, reader)); err != nil {
		d.log.Printf("withdraw the notice of %s: %s", waiting.ID, err)
	}
}

func (d *Daemon) retainTaskRequestsRead(running map[string]bool) {
	d.taskNoticeMu.Lock()
	defer d.taskNoticeMu.Unlock()
	for child := range d.taskRequestsRead {
		if _, found := running[child]; !found {
			delete(d.taskRequestsRead, child)
		}
	}
}

func (d *Daemon) publishTaskRequest(child string) {
	if task, found, err := d.Registry.TaskForChild(child); err == nil && found && task.State == registry.TaskRunning {
		d.publishEvent(taskEventRequest, child, nil)
	}
}

// A parent that archives its own child knows it stopped; cancelling as the
// parent first leaves the archive no task to tell it about.
func (d *Daemon) cancelTaskByParent(p principal, child string) bool {
	if p.Kind != principalSession {
		return false
	}
	task, found, err := d.Registry.TaskForChild(child)
	if err != nil {
		d.log.Printf("task for %s: %s", d.resolveDisplay(child), err)
	}
	if err != nil || !found || task.State != registry.TaskRunning || task.Parent != p.Claimed {
		return false
	}
	if err := d.Registry.CancelTask(child, p.Claimed, time.Now()); err != nil {
		d.log.Printf("cancel the task of %s: %s", d.resolveDisplay(child), err)
		return false
	}
	return true
}

// While a parent reads or archives its tasks, their notices wait: what it reads
// withdraws them, and a wake left armed goes out on the next pass after release.
func (d *Daemon) holdTaskNotices(parent string) func() {
	d.taskNoticeMu.Lock()
	if d.heldTaskNotices == nil {
		d.heldTaskNotices = map[string]int{}
	}
	d.heldTaskNotices[parent]++
	d.taskNoticeMu.Unlock()
	return func() {
		d.taskNoticeMu.Lock()
		if d.heldTaskNotices[parent]--; d.heldTaskNotices[parent] <= 0 {
			delete(d.heldTaskNotices, parent)
		}
		d.taskNoticeMu.Unlock()
	}
}

// The paired host announces the cancel before it answers, so the cancel may
// arrive here first with its notice armed.
func (d *Daemon) holdArchiveNotices(p principal, request map[string]any) func() {
	if p.Kind != principalSession || request["action"] != "session-archive" {
		return func() {}
	}
	return d.holdTaskNotices(p.Claimed)
}

// The host's answer names the child by its id, however the request named it.
func (d *Daemon) cancelForwardedArchiveTask(p principal, request map[string]any, reply actionReply) {
	if p.Kind != principalSession || request["action"] != "session-archive" || reply.Status < http.StatusOK || reply.Status >= http.StatusMultipleChoices {
		return
	}
	var answer struct {
		SessionID string `json:"sessionId"`
	}
	if json.Unmarshal(reply.Body, &answer) != nil || answer.SessionID == "" {
		return
	}
	_, child, _ := hosts.Split(answer.SessionID)
	if d.cancelTaskByParent(p, child) {
		d.publishTaskSettled(child, registry.TaskCancelled, "")
	}
	task, found, err := d.Registry.TaskForChild(child)
	if err != nil || !found || task.State != registry.TaskCancelled || task.Parent != p.Claimed || !task.Wake {
		return
	}
	if err := d.clearTaskWake(task.ID); err != nil {
		d.log.Printf("withdraw the cancel notice of task %d: %s", task.ID, err)
	}
}
