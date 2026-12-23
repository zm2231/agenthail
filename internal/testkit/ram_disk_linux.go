package testkit

import "golang.org/x/sys/unix"

const (
	ramDisk = "/dev/shm"
	// A container's /dev/shm is often 64 MB, which one package's tests can fill.
	ramDiskNeeds = 4 << 30
)

func hasRAMDisk() bool {
	var fs unix.Statfs_t
	if err := unix.Statfs(ramDisk, &fs); err != nil {
		return false
	}
	const wanted = unix.W_OK | unix.X_OK
	return fs.Type == unix.TMPFS_MAGIC && fs.Bavail*uint64(fs.Bsize) >= ramDiskNeeds && unix.Access(ramDisk, wanted) == nil
}
