// Package bundleswap installs a bundle in one step, so its path never stands empty.
package bundleswap

import (
	"errors"
	"fmt"
	"os"
)

func Swap(staged, installed string) error {
	info, err := os.Stat(staged)
	if err != nil {
		return fmt.Errorf("the staged bundle: %w", err)
	}
	if !info.IsDir() {
		return fmt.Errorf("the staged bundle %s is not a directory", staged)
	}
	if _, err := os.Lstat(installed); errors.Is(err, os.ErrNotExist) {
		return os.Rename(staged, installed)
	} else if err != nil {
		return err
	}
	return exchange(staged, installed)
}
