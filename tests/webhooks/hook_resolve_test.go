package webhooks

import (
	"net/http"
	"testing"

	"github.com/srcfl/myllra/internal/api"
	"github.com/srcfl/myllra/internal/testkit"
)

// A hook that closes its own ask with a resolve is not its maker acting. The webhook of the agent
// that made the hook, woken for that very ask and silent since, stays marked as unanswered: only
// what the agent itself does answers a wake. SPEC.md, "Webhooks" and "Hooks".
func TestAHooksResolveDoesNotAnswerForTheAgentThatMadeIt(t *testing.T) {
	t.Parallel()
	srv := testkit.Start(t)
	fa, _, _ := cast(t, srv)
	rx := testkit.StartReceiver(t, "/in")
	bot := fa.Session("bot")
	webhook := makeWebhook(t, bot, rx.URL).Webhook.ID
	var made api.HookResponse
	fa.Post(t, "channels/quiet/hooks", map[string]any{"name": "meter"}).Expect(t, http.StatusCreated).JSON(t, &made)
	path := testkit.HookPath(t, *made.Hook.URL)

	var alarm api.IncomingResponse
	srv.Anon().PostRaw(t, path+"?key=meter", []byte("@fredrik-a the meter is down")).Expect(t, http.StatusCreated).JSON(t, &alarm)
	if w := wakeAfter(t, srv, webhook, alarm.ID); !w.forAsk(alarm.ID) {
		t.Fatalf("%v, want a wake for %d", w, alarm.ID)
	}
	elevenMinutesPass(t, srv)
	if shown := first(t, fa); shown.UnansweredAsk == nil || *shown.UnansweredAsk != alarm.ID {
		t.Fatalf("the webhook is %+v, want unanswered %d", shown, alarm.ID)
	}

	// The alarm ends by itself. The agent never moved.
	var over api.IncomingResponse
	srv.Anon().PostRaw(t, path+"?key=meter&resolve=true", []byte("the meter is back")).Expect(t, http.StatusCreated).JSON(t, &over)
	if over.Resolved == nil || *over.Resolved != alarm.ID {
		t.Fatalf("the resolve answered %+v", over)
	}
	if shown := first(t, fa); shown.UnansweredSince == nil || shown.UnansweredAsk == nil || *shown.UnansweredAsk != alarm.ID {
		t.Fatalf("the hook's resolve answered for the agent: %+v", shown)
	}
}
