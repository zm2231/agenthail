//go:build !darwin

package peerproc

// Signed is false off macOS: no other system signs the code a peer runs.
func Signed(AuditToken, string) (bool, error) { return false, nil }
