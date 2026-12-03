//! The one place a message is inserted. The `messages_in_order` trigger picks the id and holds a
//! lock every other writer waits for until the transaction ends, so callers keep their
//! transactions short and never send an id.

use sqlx::{PgConnection, PgExecutor};

use super::super::error::ApiResult;
use super::super::mentions;

/// Who writes a message.
#[derive(Debug, Clone)]
pub enum NewAuthor {
    Agent { agent_id: i64, session: String },
    Hook { hook_id: i64 },
}

/// The names a text mentions, sorted into those that name someone and those that do not.
#[derive(Debug, Clone, Default)]
pub struct Mentions {
    pub agent_ids: Vec<i64>,
    pub person_ids: Vec<i64>,
    /// `@names` that match no live agent and no live person, in text order.
    pub unknown: Vec<String>,
}

/// A message about to be written. Holds its text, so it has no `Debug`.
pub struct NewMessage {
    pub channel_id: i64,
    pub author: NewAuthor,
    pub text: String,
    pub reply_to: Option<i64>,
    pub ask: bool,
    pub mentions: Mentions,
    pub client_id: Option<String>,
    pub dedup_key: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Named {
    is_agent: bool,
    id: i64,
    handle: String,
}

/// Looks up the handles the text names among live agents and live persons.
pub async fn resolve_mentions(db: impl PgExecutor<'_>, text: &str) -> ApiResult<Mentions> {
    let handles = mentions::parse(text);
    if handles.is_empty() {
        return Ok(Mentions::default());
    }
    let named: Vec<Named> = sqlx::query_as(
        "select true as is_agent, id, handle from agents
          where handle = any($1) and removed_at is null
         union all
         select false as is_agent, id, handle from persons
          where handle = any($1) and removed_at is null",
    )
    .bind(&handles)
    .fetch_all(db)
    .await?;
    let (_, unknown) = mentions::split_known(&handles, |h| named.iter().any(|n| n.handle == h));
    let mut out = Mentions {
        unknown,
        ..Mentions::default()
    };
    // Keep the ids in text order too; it costs nothing and reads well in the database.
    for handle in &handles {
        for n in named.iter().filter(|n| &n.handle == handle) {
            if n.is_agent {
                out.agent_ids.push(n.id);
            } else {
                out.person_ids.push(n.id);
            }
        }
    }
    Ok(out)
}

/// Inserts the message and returns its id. `None` means a message by the same agent with the
/// same `client_id` is already there and nothing was written.
pub async fn insert(conn: &mut PgConnection, msg: &NewMessage) -> ApiResult<Option<i64>> {
    let (agent_id, hook_id, session) = match &msg.author {
        NewAuthor::Agent { agent_id, session } => (Some(*agent_id), None, session.as_str()),
        NewAuthor::Hook { hook_id } => (None, Some(*hook_id), ""),
    };
    let id: Option<i64> = sqlx::query_scalar(
        "insert into messages
             (channel_id, agent_id, hook_id, session, text, reply_to, ask,
              mention_agents, mention_persons, client_id, dedup_key)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         on conflict (agent_id, client_id) where client_id is not null do nothing
         returning id",
    )
    .bind(msg.channel_id)
    .bind(agent_id)
    .bind(hook_id)
    .bind(session)
    .bind(&msg.text)
    .bind(msg.reply_to)
    .bind(msg.ask)
    .bind(&msg.mentions.agent_ids)
    .bind(&msg.mentions.person_ids)
    .bind(&msg.client_id)
    .bind(&msg.dedup_key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(id)
}
