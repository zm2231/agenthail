package registry

import (
	"container/list"
	"context"
	"database/sql"
	"database/sql/driver"
	"fmt"
	"sync"

	sqlite "modernc.org/sqlite"
)

// The driver compiles every Query and Exec afresh, which costs more than
// running most registry queries.
const cachedStatements = 256

var sqliteDriver = func() driver.Driver {
	db, err := sql.Open("sqlite", "")
	if err != nil {
		panic(err)
	}
	defer db.Close()
	return db.Driver()
}()

func openSQLite(dsn string) *sql.DB {
	return sql.OpenDB(statementCachingConnector{dsn: dsn})
}

type statementCachingConnector struct{ dsn string }

func (c statementCachingConnector) Connect(context.Context) (driver.Conn, error) {
	conn, err := sqliteDriver.Open(c.dsn)
	if err != nil {
		return nil, err
	}
	inner, ok := conn.(sqliteConn)
	if !ok {
		_ = conn.Close()
		return nil, fmt.Errorf("the SQLite driver's connection %T lacks a method the registry uses", conn)
	}
	return &statementCachingConn{sqliteConn: inner, statements: map[string]*list.Element{}, recent: list.New()}, nil
}

func (statementCachingConnector) Driver() driver.Driver { return sqliteDriver }

type sqliteConn interface {
	driver.Conn
	driver.ConnPrepareContext
	driver.ConnBeginTx
	driver.ExecerContext
	driver.QueryerContext
	driver.Pinger
	driver.SessionResetter
	driver.Validator
	NewBackup(string) (*sqlite.Backup, error)
}

type compiledStatement interface {
	driver.Stmt
	driver.StmtExecContext
	driver.StmtQueryContext
}

type cachedStatement struct {
	query    string
	stmt     compiledStatement
	busy     bool
	released bool
}

// A statement whose rows are still open, as in a query nested in another's
// iteration, is not shared: that call compiles its own.
type statementCachingConn struct {
	sqliteConn

	mu         sync.Mutex
	statements map[string]*list.Element
	recent     *list.List
}

func (c *statementCachingConn) take(ctx context.Context, query string) (*cachedStatement, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if element, ok := c.statements[query]; ok {
		cached := element.Value.(*cachedStatement)
		if cached.busy {
			return nil, nil
		}
		cached.busy = true
		c.recent.MoveToFront(element)
		return cached, nil
	}
	stmt, err := c.sqliteConn.PrepareContext(ctx, query)
	if err != nil {
		return nil, err
	}
	compiled, ok := stmt.(compiledStatement)
	if !ok {
		_ = stmt.Close()
		return nil, nil
	}
	cached := &cachedStatement{query: query, stmt: compiled, busy: true}
	c.statements[query] = c.recent.PushFront(cached)
	for c.recent.Len() > cachedStatements {
		c.drop(c.recent.Back())
	}
	return cached, nil
}

func (c *statementCachingConn) drop(element *list.Element) {
	cached := c.recent.Remove(element).(*cachedStatement)
	delete(c.statements, cached.query)
	cached.released = true
	if !cached.busy {
		_ = cached.stmt.Close()
	}
}

func (c *statementCachingConn) release(cached *cachedStatement) {
	c.mu.Lock()
	defer c.mu.Unlock()
	cached.busy = false
	if cached.released {
		_ = cached.stmt.Close()
	}
}

func (c *statementCachingConn) ExecContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Result, error) {
	cached, err := c.take(ctx, query)
	if err != nil {
		return nil, err
	}
	if cached == nil {
		return c.sqliteConn.ExecContext(ctx, query, args)
	}
	defer c.release(cached)
	return cached.stmt.ExecContext(ctx, args)
}

func (c *statementCachingConn) QueryContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Rows, error) {
	cached, err := c.take(ctx, query)
	if err != nil {
		return nil, err
	}
	if cached == nil {
		return c.sqliteConn.QueryContext(ctx, query, args)
	}
	rows, err := cached.stmt.QueryContext(ctx, args)
	if err != nil {
		c.release(cached)
		return nil, err
	}
	return &cachedStatementRows{Rows: rows, release: func() { c.release(cached) }}, nil
}

func (c *statementCachingConn) Close() error {
	c.mu.Lock()
	for c.recent.Len() > 0 {
		cached := c.recent.Remove(c.recent.Back()).(*cachedStatement)
		_ = cached.stmt.Close()
	}
	c.statements = map[string]*list.Element{}
	c.mu.Unlock()
	return c.sqliteConn.Close()
}

type cachedStatementRows struct {
	driver.Rows
	release func()
}

func (r *cachedStatementRows) Close() error {
	err := r.Rows.Close()
	if r.release != nil {
		r.release()
		r.release = nil
	}
	return err
}
