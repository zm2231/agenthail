//go:build !linux && !darwin

package proctable

func list() ([]Process, error)      { return nil, ErrUnsupported }
func lookup(int) (Process, bool)    { return Process{}, false }
func environ(int) ([]string, error) { return nil, ErrUnsupported }
