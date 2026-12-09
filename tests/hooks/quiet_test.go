package hooks

// A hook that expects posts, and the pulse: a post that writes nothing. SPEC.md, "Hooks". What
// the server writes for a quiet hook is tested in internal/core, where the clock can be set.

import (
	"net/http"
	"testing"

	"github.com/srcfl/myllra/internal/api"
	"github.com/srcfl/myllra/internal/testkit"
)

func TestAHookThatExpectsPostsSaysSoInTheList(t *testing.T) {
	t.Parallel()
	srv := testkit.Start(t)
	fa := srv.PersonWithAgent(t, "fredrik", "fredrik-a")
	fa.CreateChannel(t, "alarms")
	var made api.HookResponse
	fa.Post(t, "channels/alarms/hooks", map[string]any{"name": "till-1", "expect_every": 3600, "quiet_text": "till 1 is quiet"}).
		Expect(t, http.StatusCreated).JSON(t, &made)
	if made.Hook.ExpectEvery == nil || *made.Hook.ExpectEvery != 3600 || made.Hook.ExpectedBy == nil || made.Hook.QuietSince != nil {
		t.Fatalf("the hook is %+v", made.Hook)
	}
	fa.Post(t, "channels/alarms/hooks", map[string]any{"name": "plain"}).Expect(t, http.StatusCreated)
	fa.Post(t, "channels/alarms/hooks", map[string]any{"name": "x", "expect_every": 30}).ExpectError(t, http.StatusBadRequest, api.CodeInvalid)
	fa.Post(t, "channels/alarms/hooks", map[string]any{"name": "x", "quiet_text": "quiet"}).ExpectError(t, http.StatusBadRequest, api.CodeInvalid)

	// A hook that expects nothing is listed with the bytes it always had.
	raw := listHooks(t, fa, "alarms")
	var list api.HooksResponse
	raw.JSON(t, &list)
	if len(list.Hooks) != 2 || list.Hooks[0].ExpectEvery == nil || list.Hooks[1].ExpectEvery != nil {
		t.Fatalf("the list is %+v", list.Hooks)
	}
	plain, _ := raw.Value(t).AsObject()
	hooks, _ := plain["hooks"].AsArray()
	second, _ := hooks[1].AsObject()
	for _, field := range []string{"expect_every", "expected_by", "quiet_since", "quiet_text"} {
		if _, there := second[field]; there {
			t.Fatalf("a hook that expects nothing is listed with %s", field)
		}
	}
}

func TestAPulseAnswers204AndWritesNothing(t *testing.T) {
	t.Parallel()
	srv := testkit.Start(t)
	fa, path := setup(t, srv)
	resp := srv.Anon().PostRaw(t, path+"?pulse=true", nil).Expect(t, http.StatusNoContent)
	if len(resp.Body) != 0 {
		t.Fatalf("a pulse answered a body: %s", resp.Body)
	}
	// A body is not read as a message either.
	srv.Anon().PostRaw(t, path+"?pulse=true&next=7200", []byte("ignored")).Expect(t, http.StatusNoContent)
	var read api.MessagesResponse
	fa.Get(t, "channels/alarms/messages").Expect(t, http.StatusOK).JSON(t, &read)
	if len(read.Messages) != 0 {
		t.Fatalf("a pulse wrote %d messages", len(read.Messages))
	}
	var list api.HooksResponse
	listHooks(t, fa, "alarms").JSON(t, &list)
	if list.Hooks[0].LastUsedAt == nil {
		t.Fatal("a pulse did not count as a use of the hook")
	}

	srv.Anon().PostRaw(t, path+"?pulse=true&next=30", nil).ExpectError(t, http.StatusBadRequest, api.CodeInvalid)
	srv.Anon().PostRaw(t, path+"?pulse=true&next=soon", nil).ExpectError(t, http.StatusBadRequest, api.CodeInvalid)
	srv.Anon().PostRaw(t, path+"?pulse=perhaps", []byte("x")).ExpectError(t, http.StatusBadRequest, api.CodeInvalid)
	srv.Anon().PostRaw(t, "/in/myllra_in_nothing-here?pulse=true", nil).ExpectError(t, http.StatusNotFound, api.CodeNotFound)
	// Without pulse the post is a message as before, and next is not read, whatever it holds:
	// a monitor may well send a parameter of that name for its own ends.
	incoming(t, srv, path+"?pulse=false&next=30", "disk full", http.StatusCreated)
	incoming(t, srv, path+"?pulse=false&next=abc", "disk still full", http.StatusCreated)
	incoming(t, srv, path+"?next=https://example.com/runbook", "disk full as ever", http.StatusCreated)
	fa.Get(t, "channels/alarms/messages").Expect(t, http.StatusOK).JSON(t, &read)
	if len(read.Messages) != 3 {
		t.Fatalf("%d messages in alarms, want the three posts", len(read.Messages))
	}
}
