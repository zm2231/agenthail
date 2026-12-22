package registry

import (
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/klauspost/compress/zstd"
)

const (
	compressedBackupSuffix = ".zst"
	sqliteHeaderSize       = 100
	sqliteHeaderMagic      = "SQLite format 3\x00"
	sqliteUserVersionAt    = 60
)

func compressedBackupPath(path, key string) string {
	return migrationBackupPath(path, key) + compressedBackupSuffix
}

// existingMigrationBackup is the copy for a key, or "" when there is none.
func existingMigrationBackup(path, key string) string {
	for _, file := range []string{compressedBackupPath(path, key), migrationBackupPath(path, key)} {
		if _, err := os.Stat(file); err == nil {
			return file
		}
	}
	return ""
}

// CompressMigrationBackups replaces each plain pre-migration copy beside the
// registry with a compressed one and reports how many it replaced. A copy it
// fails on, or that ctx ends during, stays as it was and still restores.
func (r *Registry) CompressMigrationBackups(ctx context.Context) (int, error) {
	var failures []error
	compressed := 0
	for _, key := range migrationBackups(r.diskPath()) {
		done, err := compressBackup(ctx, migrationBackupPath(r.diskPath(), key))
		if done {
			compressed++
		}
		failures = append(failures, err)
	}
	return compressed, errors.Join(failures...)
}

// A copy for one schema in both forms means a crash after the rename, so the compressed one is whole.
func compressBackup(ctx context.Context, plain string) (bool, error) {
	compressed := plain + compressedBackupSuffix
	temporary := compressed + ".tmp"
	_ = os.Remove(temporary)
	if _, err := os.Stat(plain); os.IsNotExist(err) {
		return false, nil
	}
	if _, err := os.Stat(compressed); err == nil {
		return false, os.Remove(plain)
	}
	defer os.Remove(temporary)
	if err := writeCompressedCopy(ctx, plain, temporary); err != nil {
		return false, fmt.Errorf("compress %s: %w", plain, err)
	}
	if err := ctx.Err(); err != nil {
		return false, fmt.Errorf("compress %s: %w", plain, err)
	}
	if err := os.Rename(temporary, compressed); err != nil {
		return false, fmt.Errorf("compress %s: %w", plain, err)
	}
	if err := syncDirectory(filepath.Dir(compressed)); err != nil {
		return false, fmt.Errorf("compress %s: %w", plain, err)
	}
	err := os.Remove(plain)
	if os.IsNotExist(err) {
		// Another process's migration pruned this copy while it was being compressed.
		return false, os.Remove(compressed)
	}
	return true, err
}

type readerUntil struct {
	ctx context.Context
	io.Reader
}

func (r readerUntil) Read(p []byte) (int, error) {
	if err := r.ctx.Err(); err != nil {
		return 0, err
	}
	return r.Reader.Read(p)
}

func writeCompressedCopy(ctx context.Context, from, to string) error {
	source, err := os.Open(from)
	if err != nil {
		return err
	}
	defer source.Close()
	destination, err := os.OpenFile(to, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	defer destination.Close()
	encoder, err := zstd.NewWriter(destination, zstd.WithEncoderConcurrency(1))
	if err != nil {
		return err
	}
	if _, err := io.Copy(encoder, readerUntil{ctx, source}); err != nil {
		return errors.Join(err, encoder.Close())
	}
	if err := encoder.Close(); err != nil {
		return err
	}
	if err := destination.Sync(); err != nil {
		return err
	}
	return destination.Close()
}

func syncDirectory(path string) error {
	directory, err := os.Open(path)
	if err != nil {
		return err
	}
	defer directory.Close()
	return directory.Sync()
}

// backupSchema is the schema of a pre-migration copy in either form, or -1 when it cannot be read.
func backupSchema(file string) int {
	if !strings.HasSuffix(file, compressedBackupSuffix) {
		return schemaOf(file)
	}
	source, err := os.Open(file)
	if err != nil {
		return -1
	}
	defer source.Close()
	decoder, err := zstd.NewReader(source, zstd.WithDecoderConcurrency(1))
	if err != nil {
		return -1
	}
	defer decoder.Close()
	return schemaInHeader(decoder)
}

func schemaInHeader(database io.Reader) int {
	header := make([]byte, sqliteHeaderSize)
	if _, err := io.ReadFull(database, header); err != nil || string(header[:len(sqliteHeaderMagic)]) != sqliteHeaderMagic {
		return -1
	}
	return int(int32(binary.BigEndian.Uint32(header[sqliteUserVersionAt:])))
}
