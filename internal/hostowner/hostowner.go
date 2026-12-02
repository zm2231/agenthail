package hostowner

import "time"

// Grace outlasts a daemon restart or package update, so a returning daemon keeps its sessions.
const Grace = 5 * time.Minute
