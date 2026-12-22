package daemon

import (
	"crypto/sha256"
	"encoding"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"reflect"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/browserhost"
	"github.com/zm2231/agenthail/internal/surface"
)

// savedViewsEdition is raised when a saved value changes its meaning and keeps
// its shape, which savedViewsShape cannot see.
const savedViewsEdition = 1

// savedUntyped names what a build puts in the saved fields declared as any.
var savedUntyped = map[string][]reflect.Type{
	"dashboardState.Daemon": {reflect.TypeFor[dashboardHost](), reflect.TypeFor[[]dashboardHostHealth](), reflect.TypeFor[browserhost.Status]()},
}

// savedEncoders names what the saved types with their own JSON encoding write:
// a type whose fields it takes, or text. A json.RawMessage holds a value the
// registry stores, which every build passes on as it is.
var savedEncoders = map[reflect.Type]any{
	reflect.TypeFor[SessionViewSnapshot]():   reflect.TypeFor[sessionViewRow](),
	reflect.TypeFor[time.Time]():             "RFC 3339 time",
	reflect.TypeFor[json.RawMessage]():       "stored JSON",
	reflect.TypeFor[surface.PersonMessage](): "turn or note",
}

// savedViewsFormat identifies the JSON this build saves and serves its views
// in: two builds with the same format can read each other's.
var savedViewsFormat = sync.OnceValues(func() (string, error) {
	shape := &viewShape{seen: map[reflect.Type]bool{}}
	fmt.Fprintf(&shape.text, "edition %d ", savedViewsEdition)
	if err := shape.add(reflect.TypeFor[savedViews](), "savedViews"); err != nil {
		return "", err
	}
	sum := sha256.Sum256([]byte(shape.text.String()))
	return hex.EncodeToString(sum[:]), nil
})

type viewShape struct {
	text strings.Builder
	seen map[reflect.Type]bool
}

func (s *viewShape) add(t reflect.Type, at string) error {
	fmt.Fprintf(&s.text, "%s ", t.Kind())
	if encodesItself(t) {
		written, known := savedEncoders[t]
		if !known {
			return fmt.Errorf("%s writes its own JSON at %s: say what in savedEncoders", t, at)
		}
		if text, ok := written.(string); ok {
			s.text.WriteString(text + " ")
			return nil
		}
		if err := s.add(written.(reflect.Type), at); err != nil {
			return err
		}
	}
	switch t.Kind() {
	case reflect.Interface:
		values, known := savedUntyped[at]
		if !known {
			return fmt.Errorf("%s holds any value: name its types in savedUntyped", at)
		}
		for _, value := range values {
			if err := s.add(value, at); err != nil {
				return err
			}
		}
	case reflect.Pointer, reflect.Slice, reflect.Array:
		return s.add(t.Elem(), at)
	case reflect.Map:
		if err := s.add(t.Key(), at); err != nil {
			return err
		}
		return s.add(t.Elem(), at)
	case reflect.Struct:
		return s.addStruct(t)
	}
	return nil
}

func (s *viewShape) addStruct(t reflect.Type) error {
	fmt.Fprintf(&s.text, "%s ", t.Name())
	if s.seen[t] {
		return nil
	}
	s.seen[t] = true
	for i := range t.NumField() {
		field := t.Field(i)
		if !field.IsExported() && !field.Anonymous {
			continue
		}
		fmt.Fprintf(&s.text, "{%s %s ", field.Name, field.Tag.Get("json"))
		if err := s.add(field.Type, t.Name()+"."+field.Name); err != nil {
			return err
		}
		s.text.WriteString("} ")
	}
	return nil
}

func encodesItself(t reflect.Type) bool {
	if t.Kind() == reflect.Pointer || t.Kind() == reflect.Interface {
		return false
	}
	pointer := reflect.PointerTo(t)
	return pointer.Implements(reflect.TypeFor[json.Marshaler]()) || pointer.Implements(reflect.TypeFor[encoding.TextMarshaler]())
}
