package systems

import "runtime"

var desktop = runtime.GOOS == "darwin"

func Plain() int { return 1 }

func Named(ask bool) string {
	if !ask {
		return ""
	}
	return runtime.GOOS
}

func Desktop() bool { return desktop }
