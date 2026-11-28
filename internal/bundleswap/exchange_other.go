//go:build !darwin

package bundleswap

import "errors"

func exchange(a, b string) error {
	return errors.New("swapping bundles needs macOS")
}
