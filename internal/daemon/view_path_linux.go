package daemon

import (
	"os"
	"strconv"
)

func openedPath(file *os.File) (string, error) {
	return os.Readlink("/proc/self/fd/" + strconv.Itoa(int(file.Fd())))
}
