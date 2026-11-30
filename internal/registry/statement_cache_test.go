package registry

import (
	"fmt"
	"path/filepath"
	"testing"
)

func TestAQueryRunAgainWhileItsRowsAreOpenReadsBothInFull(t *testing.T) {
	db := openSQLite(filepath.Join(t.TempDir(), "cache.db"))
	defer db.Close()
	db.SetMaxOpenConns(1)
	if _, err := db.Exec(`CREATE TABLE n (v INTEGER); INSERT INTO n VALUES (1), (2), (3)`); err != nil {
		t.Fatal(err)
	}
	tx, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	const query = `SELECT v FROM n WHERE v >= ? ORDER BY v`
	outer, err := tx.Query(query, 1)
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for outer.Next() {
		var v int
		if err := outer.Scan(&v); err != nil {
			t.Fatal(err)
		}
		inner, err := tx.Query(query, v)
		if err != nil {
			t.Fatal(err)
		}
		count := 0
		for inner.Next() {
			count++
		}
		if err := inner.Close(); err != nil {
			t.Fatal(err)
		}
		for i := 0; i <= cachedStatements; i++ {
			if _, err := tx.Exec(fmt.Sprintf(`SELECT %d`, i)); err != nil {
				t.Fatal(err)
			}
		}
		got = append(got, fmt.Sprintf("%d:%d", v, count))
	}
	if err := outer.Close(); err != nil {
		t.Fatal(err)
	}
	if fmt.Sprint(got) != "[1:3 2:2 3:1]" {
		t.Fatalf("got %v, want every outer row with its full inner count", got)
	}
	if first := 0; tx.QueryRow(query, 2).Scan(&first) != nil || first != 2 {
		t.Fatalf("first=%d, want the evicted query compiled again to read 2", first)
	}
}
