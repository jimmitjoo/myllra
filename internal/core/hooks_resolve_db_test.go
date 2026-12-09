package core_test

import (
	"testing"
	"time"

	"github.com/srcfl/myllra/internal/api"
)

// A resolve finds its ask before it takes the ask's lock. An ask that is redacted in between must
// get neither the line as a reply nor a claim: the resolve looks again once it holds the lock.
func TestAResolveLeavesAnAskRedactedWhileItWaitedForTheLock(t *testing.T) {
	w := newClaimsWorld(t)
	fa := w.personWithAgent("fredrik", "fredrik-a")
	w.team("alarms", false, fa)
	_, token := w.hook(fa, "alarms", "grafana", nil)
	key := "disk"
	alarm, err := w.hookPost(token, &key, "disk full, password hunter2")
	if err != nil {
		t.Fatal(err)
	}

	// A redaction that has not committed yet holds the ask's row.
	redaction, err := w.db.Pool.Begin(w.ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer redaction.Rollback(w.ctx)
	if _, err := redaction.Exec(w.ctx, "update messages set text = '', redacted_at = now() where id = $1", alarm.ID); err != nil {
		t.Fatal(err)
	}
	type outcome struct {
		answer api.IncomingResponse
		err    error
	}
	resolved := make(chan outcome, 1)
	go func() {
		answer, err := w.s.HookPost(w.ctx, token, &key, true, []byte("disk has room again"))
		resolved <- outcome{answer, err}
	}()
	// The resolve found the ask, which was not redacted for it yet, and now waits for the row.
	for waiting, deadline := int64(0), time.Now().Add(10*time.Second); waiting == 0; {
		if time.Now().After(deadline) {
			t.Fatal("the resolve never waited for the ask's lock")
		}
		time.Sleep(10 * time.Millisecond)
		waiting = w.id(`select count(*) from pg_stat_activity
		                 where datname = current_database() and wait_event_type = 'Lock'`)
	}
	if err := redaction.Commit(w.ctx); err != nil {
		t.Fatal(err)
	}

	got := <-resolved
	if got.err != nil {
		t.Fatal(got.err)
	}
	line := w.message(got.answer.ID)
	if got.answer.Resolved != nil || line.ReplyTo != nil || line.Ask || line.Channel != "alarms" {
		t.Fatalf("the resolve answered %+v and wrote %+v", got.answer, line)
	}
	if claims := w.id("select count(*) from claims where message_id = $1", alarm.ID); claims != 0 {
		t.Fatalf("the redacted ask got %d claims", claims)
	}
	if replies := w.replies(alarm.ID); replies != 0 {
		t.Fatalf("the redacted ask got %d replies", replies)
	}
}
