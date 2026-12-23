package ledger

import (
	"bufio"
	"bytes"
	"cmp"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"
)

const setAsideFolder = "ledger-set-aside"

func SetAsideDir(registryPath string) string {
	return filepath.Join(filepath.Dir(registryPath), setAsideFolder)
}

type setAsideHeader struct {
	ProjectKey string `json:"projectKey"`
	Owner      string `json:"owner"`
	First      int64  `json:"firstPosition"`
	Events     int    `json:"events"`
	Resent     int    `json:"resent"`
}

type SetAside struct {
	File   string     `json:"file"`
	Events int        `json:"events"`
	Resent int        `json:"resent"`
	At     time.Time  `json:"at"`
	Reused []ReusedID `json:"reusedIds,omitempty"`
}

var unsafeInFileName = regexp.MustCompile(`[^A-Za-z0-9._-]+`)

// WriteSetAside names the file from its content, so an interrupted repair that runs again writes the same one.
func WriteSetAside(dir, projectKey, owner string, r Repair) (string, error) {
	var data bytes.Buffer
	out := json.NewEncoder(&data)
	out.SetEscapeHTML(false)
	if err := out.Encode(setAsideHeader{ProjectKey: projectKey, Owner: owner, First: r.First, Events: len(r.SetAside), Resent: len(r.Resend)}); err != nil {
		return "", err
	}
	for i, wire := range ToWire(r.SetAside) {
		wire.Seq = r.SetAside[i].OwnerSeq
		if err := out.Encode(wire); err != nil {
			return "", err
		}
	}
	resent := make([]int64, len(r.Resend))
	for i, e := range r.Resend {
		resent[i] = e.OriginSeq
	}
	name := fmt.Sprintf("%s-%d-%s.jsonl", unsafeInFileName.ReplaceAllString(ProjectSlug(projectKey), "-"), r.First, contentHash(fmt.Append(bytes.Clone(data.Bytes()), resent)))
	path := filepath.Join(dir, name)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", err
	}
	if err := writeDurably(path, data.Bytes()); err != nil {
		return "", err
	}
	return path, errors.Join(syncDir(dir), syncDir(filepath.Dir(dir)))
}

func writeDurably(path string, data []byte) error {
	file, err := os.CreateTemp(filepath.Dir(path), ".writing-*")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	if _, err := file.Write(data); err != nil {
		file.Close()
		return err
	}
	if err := file.Sync(); err != nil {
		file.Close()
		return err
	}
	if err := file.Close(); err != nil {
		return err
	}
	return os.Rename(file.Name(), path)
}

func syncDir(path string) error {
	dir, err := os.Open(path)
	if err != nil {
		return err
	}
	defer dir.Close()
	return dir.Sync()
}

// SetAsides leaves out a file whose events are still in the log: its repair has not happened, or the owner has them back.
func (s *Store) SetAsides(dir, projectKey string, skip map[string]bool) ([]SetAside, error) {
	entries, err := os.ReadDir(dir)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	} else if err != nil {
		return nil, err
	}
	var now map[string]Event
	var found []SetAside
	for _, entry := range entries {
		path := filepath.Join(dir, entry.Name())
		if strings.HasPrefix(entry.Name(), ".") || filepath.Ext(path) != ".jsonl" || skip[path] {
			continue
		}
		header, events, err := readSetAside(path, projectKey)
		if errors.Is(err, fs.ErrNotExist) {
			continue
		} else if err != nil {
			return nil, fmt.Errorf("%s: %w", path, err)
		}
		if header.ProjectKey != projectKey {
			continue
		}
		held, err := s.holdsAny(projectKey, events)
		if err != nil {
			return nil, err
		}
		if held {
			continue
		}
		info, err := entry.Info()
		if err != nil {
			continue
		}
		if now == nil {
			if now, err = s.issuedNow(projectKey); err != nil {
				return nil, err
			}
		}
		found = append(found, SetAside{File: path, Events: header.Events, Resent: header.Resent, At: info.ModTime(), Reused: reusedIDs(events, now)})
	}
	slices.SortFunc(found, func(a, b SetAside) int {
		return cmp.Or(a.At.Compare(b.At), cmp.Compare(a.File, b.File))
	})
	return found, nil
}

func readSetAside(path, projectKey string) (setAsideHeader, []Event, error) {
	var header setAsideHeader
	file, err := os.Open(path)
	if err != nil {
		return header, nil, err
	}
	defer file.Close()
	in := json.NewDecoder(bufio.NewReader(file))
	if err := in.Decode(&header); err != nil || header.ProjectKey != projectKey {
		return header, nil, err
	}
	wire := make([]WireEvent, header.Events)
	for i := range wire {
		if err := in.Decode(&wire[i]); err != nil {
			return header, nil, err
		}
	}
	return header, FromWire(projectKey, wire), nil
}

// An event's number is no way to find it: it may have been given a new one since.
func (s *Store) holdsAny(projectKey string, events []Event) (bool, error) {
	if len(events) == 0 {
		return false, nil
	}
	aside := make(map[string][]Event, len(events))
	oldest := events[0].Stamp
	for _, e := range events {
		aside[e.Stamp] = append(aside[e.Stamp], e)
		oldest = min(oldest, e.Stamp)
	}
	rows, err := s.read.Query(`SELECT `+eventColumns+` FROM ledger_events WHERE project_key=? AND created_at>=?`, projectKey, oldest)
	if err != nil {
		return false, err
	}
	defer rows.Close()
	for rows.Next() {
		kept, err := scanEvent(rows)
		if err != nil {
			return false, err
		}
		if slices.ContainsFunc(aside[kept.Stamp], func(e Event) bool { return e.ActorHostID == kept.ActorHostID && sameContent(e, kept) }) {
			return true, nil
		}
	}
	return false, rows.Err()
}
