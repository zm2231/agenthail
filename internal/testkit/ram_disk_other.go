//go:build !linux

package testkit

const ramDisk = ""

func hasRAMDisk() bool { return false }
