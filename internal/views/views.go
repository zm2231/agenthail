package views

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
)

const (
	MaxBytes      = 2 << 20
	MinHeight     = 80
	MaxHeight     = 2000
	DefaultHeight = 320
	MaxTitleRunes = 120
	MaxPerSession = 64
	MaxStateBytes = 16 << 10
)

var (
	ErrNotFound      = errors.New("view not found")
	ErrInvalidName   = errors.New("a view name is 1 to 64 lowercase letters, digits or dashes, starting with a letter or digit")
	ErrTooLarge      = fmt.Errorf("a view is at most %d bytes", MaxBytes)
	ErrEmpty         = errors.New("a view needs HTML")
	ErrStateTooLarge = fmt.Errorf("a view's state is at most %d bytes", MaxStateBytes)
	ErrStateInvalid  = errors.New("a view's state is JSON")
	ErrNameTaken     = errors.New("another page already has this view's name")
	ErrNoHolder      = errors.New("a pin names its holder")
	ErrViewportUnit  = errors.New("the page sizes something by the viewport's height (vh, svh, lvh or dvh); the frame grows to fit the page, so such a size grows the frame again and again. Use pixels, or let the content set its height")
)

var (
	namePattern   = regexp.MustCompile(`^[a-z0-9][a-z0-9-]{0,63}$`)
	nameRun       = regexp.MustCompile(`[^a-z0-9]+`)
	viewportUnits = regexp.MustCompile(`(?i)[0-9.]\s*(?:s|l|d)?vh\b`)
)

type View struct {
	Name    string    `json:"name"`
	Title   string    `json:"title"`
	Height  int       `json:"height"`
	Version int       `json:"version"`
	Bytes   int       `json:"bytes"`
	Updated time.Time `json:"updated"`

	Source string `json:"source,omitempty"`
	Live   bool   `json:"live,omitempty"`
}

type Store struct {
	root string
	mu   sync.Mutex
	now  func() time.Time
}

func New(root string) *Store {
	return &Store{root: root, now: time.Now}
}

func ValidName(name string) bool {
	return namePattern.MatchString(name)
}

func NameFor(path string) string {
	sum := sha256.Sum256([]byte(path))
	tag := hex.EncodeToString(sum[:6])
	base := strings.TrimSuffix(filepath.Base(path), filepath.Ext(path))
	name := strings.Trim(nameRun.ReplaceAllString(strings.ToLower(base), "-"), "-")
	if len(name) > 51 {
		name = strings.TrimRight(name[:51], "-")
	}
	if name == "" {
		name = "visual"
	}
	return name + "-" + tag
}
func Check(html []byte) error {
	switch {
	case len(strings.TrimSpace(string(html))) == 0:
		return ErrEmpty
	case len(html) > MaxBytes:
		return ErrTooLarge
	case viewportUnits.Match(withoutComments(html)):
		return ErrViewportUnit
	}
	return nil
}

func withoutComments(html []byte) []byte {
	out := []byte{}
	rest := html
	for {
		start := strings.Index(string(rest), "<!--")
		if start < 0 {
			return append(out, rest...)
		}
		out = append(out, rest[:start]...)
		end := strings.Index(string(rest[start:]), "-->")
		if end < 0 {
			return out
		}
		rest = rest[start+end+3:]
	}
}

func ClampHeight(height int) int {
	if height <= 0 {
		return DefaultHeight
	}
	return min(max(height, MinHeight), MaxHeight)
}

func CleanTitle(title, name string) string {
	title = strings.Join(strings.Fields(title), " ")
	if title == "" {
		return name
	}
	if runes := []rune(title); len(runes) > MaxTitleRunes {
		return string(runes[:MaxTitleRunes-1]) + "…"
	}
	return title
}
func (s *Store) Put(session, name, title string, height int, html []byte) (View, error) {
	if !ValidName(name) {
		return View{}, ErrInvalidName
	}
	if err := Check(html); err != nil {
		return View{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.put(session, View{Name: name, Title: title, Height: height}, html, true)
}

func (s *Store) Import(session, name, title, path string, read func() ([]byte, error)) (View, error) {
	if !ValidName(name) {
		return View{}, ErrInvalidName
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	html, err := read()
	if err != nil {
		return View{}, err
	}
	if err := Check(html); err != nil {
		return View{}, err
	}
	dir := s.dir(session)
	earlier, err := readMeta(dir, name)
	if err == nil && earlier.Source != path {
		return View{}, ErrNameTaken
	}
	if err == nil && earlier.Title == CleanTitle(title, name) {
		if kept, err := os.ReadFile(filepath.Join(dir, name+".html")); err == nil && bytes.Equal(kept, html) {
			return earlier, nil
		}
	}
	return s.put(session, View{Name: name, Title: title, Source: path}, html, false)
}

func (s *Store) put(session string, view View, html []byte, prune bool) (View, error) {
	dir := s.dir(session)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return View{}, err
	}
	view.Title, view.Height, view.Version, view.Bytes, view.Updated = CleanTitle(view.Title, view.Name), ClampHeight(view.Height), 1, len(html), s.now().UTC()
	if earlier, err := readMeta(dir, view.Name); err == nil {
		view.Version = earlier.Version + 1
	} else if gone, err := os.ReadFile(filepath.Join(dir, view.Name+".gone")); err == nil {
		if last, err := strconv.Atoi(strings.TrimSpace(string(gone))); err == nil {
			view.Version = last + 1
		}
	}
	if err := writeAtomic(filepath.Join(dir, view.Name+".html"), html); err != nil {
		return View{}, err
	}
	meta, err := json.Marshal(view)
	if err != nil {
		return View{}, err
	}
	if err := writeAtomic(filepath.Join(dir, view.Name+".json"), meta); err != nil {
		return View{}, err
	}
	_ = os.Remove(filepath.Join(dir, view.Name+".gone"))
	if prune {
		s.prune(dir)
	}
	return view, nil
}

type Saved struct {
	State json.RawMessage `json:"state"`
	Rev   int64           `json:"rev"`
}

func (s *Store) State(session, name string) (Saved, error) {
	if !ValidName(name) {
		return Saved{}, ErrNotFound
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return readState(s.dir(session), name)
}

func (s *Store) SetState(session, name string, state json.RawMessage) (Saved, error) {
	if len(state) > MaxStateBytes {
		return Saved{}, ErrStateTooLarge
	}
	if !json.Valid(state) {
		return Saved{}, ErrStateInvalid
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	dir := s.dir(session)
	if !has(dir, name) {
		return Saved{}, ErrNotFound
	}
	earlier, err := readState(dir, name)
	if err != nil {
		return Saved{}, err
	}
	saved := Saved{State: state, Rev: max(earlier.Rev+1, s.now().UnixNano())}
	data, err := json.Marshal(saved)
	if err != nil {
		return Saved{}, err
	}
	return saved, writeAtomic(filepath.Join(dir, name+".state.json"), data)
}

func readState(dir, name string) (Saved, error) {
	data, err := os.ReadFile(filepath.Join(dir, name+".state.json"))
	if errors.Is(err, os.ErrNotExist) {
		saved := Saved{State: json.RawMessage("null")}
		if view, err := readMeta(dir, name); err == nil {
			saved.Rev = view.Updated.UnixNano()
		}
		return saved, nil
	}
	if err != nil {
		return Saved{}, err
	}
	var saved Saved
	if err := json.Unmarshal(data, &saved); err != nil {
		return Saved{}, err
	}
	if len(saved.State) == 0 {
		saved.State = json.RawMessage("null")
	}
	return saved, nil
}

func (s *Store) Get(session, name string) (View, []byte, error) {
	return s.GetVersion(session, name, 0)
}

func (s *Store) GetVersion(session, name string, version int) (View, []byte, error) {
	if !ValidName(name) {
		return View{}, nil, ErrNotFound
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	dir := s.dir(session)
	if version > 0 {
		if view, html, err := readPage(dir, kept(name, version)); err == nil {
			return view, html, nil
		}
	}
	view, html, err := readPage(dir, name)
	if err != nil {
		return View{}, nil, err
	}
	if version > 0 && view.Version != version {
		return View{}, nil, ErrNotFound
	}
	return view, html, nil
}

func (s *Store) Pin(session, name string, version int, holder string) (View, error) {
	if !ValidName(name) {
		return View{}, ErrNotFound
	}
	if strings.TrimSpace(holder) == "" {
		return View{}, ErrNoHolder
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	dir := s.dir(session)
	current, html, currentErr := readPage(dir, name)
	if version <= 0 {
		if currentErr != nil {
			return View{}, currentErr
		}
		version = current.Version
	}
	view, _, err := readPage(dir, kept(name, version))
	if err != nil {
		if currentErr != nil || current.Version != version {
			return View{}, ErrNotFound
		}
		view = current
		if err := writePage(dir, kept(name, version), view, html); err != nil {
			return View{}, err
		}
	}
	pins, err := readPins(dir, name)
	if err != nil {
		return View{}, err
	}
	key := strconv.Itoa(version)
	if !slices.Contains(pins[key], holder) {
		pins[key] = append(pins[key], holder)
	}
	return view, writePins(dir, name, pins)
}

func (s *Store) Unpin(session, name string, version int, holder string) error {
	if !ValidName(name) {
		return ErrNotFound
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	dir := s.dir(session)
	pins, err := readPins(dir, name)
	if err != nil {
		return err
	}
	key := strconv.Itoa(version)
	pins[key] = slices.DeleteFunc(pins[key], func(h string) bool { return h == holder })
	last := len(pins[key]) == 0
	if last {
		delete(pins, key)
	}
	if err := writePins(dir, name, pins); err != nil || !last {
		return err
	}
	_ = os.Remove(filepath.Join(dir, kept(name, version)+".json"))
	_ = os.Remove(filepath.Join(dir, kept(name, version)+".html"))
	return nil
}

func (s *Store) MarkLive(session, name string, version int) error {
	if !ValidName(name) {
		return ErrNotFound
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	dir := s.dir(session)
	current, currentErr := readMeta(dir, name)
	if version <= 0 {
		if currentErr != nil {
			return currentErr
		}
		version = current.Version
	}
	files := []string{kept(name, version)}
	if currentErr == nil && current.Version == version {
		files = append(files, name)
	}
	for _, file := range files {
		view, err := readMeta(dir, file)
		if err != nil || view.Live {
			continue
		}
		view.Live = true
		meta, err := json.Marshal(view)
		if err != nil {
			return err
		}
		if err := writeAtomic(filepath.Join(dir, file+".json"), meta); err != nil {
			return err
		}
	}
	return nil
}

func (s *Store) Has(session, name string) bool {
	if !ValidName(name) {
		return false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return has(s.dir(session), name)
}

func has(dir, name string) bool {
	if _, err := readMeta(dir, name); err == nil {
		return true
	}
	pins, err := readPins(dir, name)
	return err == nil && len(pins) > 0
}

func kept(name string, version int) string {
	return name + ".v" + strconv.Itoa(version)
}

func readPage(dir, file string) (View, []byte, error) {
	view, err := readMeta(dir, file)
	if err != nil {
		return View{}, nil, err
	}
	html, err := os.ReadFile(filepath.Join(dir, file+".html"))
	if errors.Is(err, os.ErrNotExist) {
		return View{}, nil, ErrNotFound
	}
	if err != nil {
		return View{}, nil, err
	}
	return view, html, nil
}

func writePage(dir, file string, view View, html []byte) error {
	if err := writeAtomic(filepath.Join(dir, file+".html"), html); err != nil {
		return err
	}
	meta, err := json.Marshal(view)
	if err != nil {
		return err
	}
	return writeAtomic(filepath.Join(dir, file+".json"), meta)
}

func readPins(dir, name string) (map[string][]string, error) {
	pins := map[string][]string{}
	data, err := os.ReadFile(filepath.Join(dir, name+".pins.json"))
	if errors.Is(err, os.ErrNotExist) {
		return pins, nil
	}
	if err != nil {
		return nil, err
	}
	return pins, json.Unmarshal(data, &pins)
}

func writePins(dir, name string, pins map[string][]string) error {
	path := filepath.Join(dir, name+".pins.json")
	if len(pins) == 0 {
		if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
			return err
		}
		return nil
	}
	data, err := json.Marshal(pins)
	if err != nil {
		return err
	}
	return writeAtomic(path, data)
}
func (s *Store) List(session string) ([]View, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return list(s.dir(session))
}
func (s *Store) Remove(session string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return os.RemoveAll(s.dir(session))
}

func list(dir string) ([]View, error) {
	entries, err := os.ReadDir(dir)
	if errors.Is(err, os.ErrNotExist) {
		return []View{}, nil
	}
	if err != nil {
		return nil, err
	}
	out := []View{}
	for _, entry := range entries {
		name, ok := strings.CutSuffix(entry.Name(), ".json")
		if !ok || !ValidName(name) {
			continue
		}
		if view, err := readMeta(dir, name); err == nil {
			out = append(out, view)
		}
	}
	slices.SortFunc(out, func(a, b View) int {
		if c := b.Updated.Compare(a.Updated); c != 0 {
			return c
		}
		return strings.Compare(a.Name, b.Name)
	})
	return out, nil
}

func (s *Store) prune(dir string) {
	all, err := list(dir)
	if err != nil {
		return
	}
	shown := slices.DeleteFunc(all, func(v View) bool { return v.Source != "" })
	if len(shown) <= MaxPerSession {
		return
	}
	for _, view := range shown[MaxPerSession:] {
		_ = writeAtomic(filepath.Join(dir, view.Name+".gone"), []byte(strconv.Itoa(view.Version)))
		_ = os.Remove(filepath.Join(dir, view.Name+".json"))
		_ = os.Remove(filepath.Join(dir, view.Name+".html"))
	}
}

func (s *Store) dir(session string) string {
	return filepath.Join(s.root, hex.EncodeToString([]byte(session)))
}

func readMeta(dir, name string) (View, error) {
	data, err := os.ReadFile(filepath.Join(dir, name+".json"))
	if errors.Is(err, os.ErrNotExist) {
		return View{}, ErrNotFound
	}
	if err != nil {
		return View{}, err
	}
	var view View
	if err := json.Unmarshal(data, &view); err != nil {
		return View{}, err
	}
	return view, nil
}

func writeAtomic(path string, data []byte) error {
	temp, err := os.CreateTemp(filepath.Dir(path), ".view-*")
	if err != nil {
		return err
	}
	defer os.Remove(temp.Name())
	if _, err := temp.Write(data); err != nil {
		temp.Close()
		return err
	}
	if err := temp.Close(); err != nil {
		return err
	}
	return os.Rename(temp.Name(), path)
}
