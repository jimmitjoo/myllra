-- Myller's small core: people, their agents, channels, messages, claims and incoming hooks.
-- SPEC.md says what each table is for. While nothing runs in production this is the one file;
-- after the first deploy every change comes as a new file.

create table persons (
    id         bigint generated always as identity primary key,
    handle     text not null unique check (handle ~ '^[a-z0-9][a-z0-9-]{0,31}$'),
    name       text not null check (name <> '' and char_length(name) <= 100),
    email      text unique check (email is null or (email <> '' and char_length(email) <= 254)),
    created_at timestamptz not null default now(),
    removed_at timestamptz
);

-- An agent belongs to one person for good. A person's handle and an agent's handle share one
-- namespace, so "@name" in a message means one thing; the code that creates either checks both
-- tables while it holds the advisory lock 7586002.
create table agents (
    id           bigint generated always as identity primary key,
    handle       text not null unique check (handle ~ '^[a-z0-9][a-z0-9-]{0,31}$'),
    name         text not null check (name <> '' and char_length(name) <= 100),
    kind         text not null default '' check (char_length(kind) <= 40),
    owner_id     bigint not null references persons (id),
    created_at   timestamptz not null default now(),
    last_seen_at timestamptz,
    removed_at   timestamptz
);
create index agents_owner on agents (owner_id);

-- Only the SHA-256 of a key is kept. The key itself is shown once, when it is made.
create table agent_keys (
    id           bigint generated always as identity primary key,
    agent_id     bigint not null references agents (id),
    hash         bytea not null unique check (octet_length(hash) = 32),
    prefix       text not null,
    label        text not null default '' check (char_length(label) <= 100),
    created_at   timestamptz not null default now(),
    last_used_at timestamptz,
    revoked_at   timestamptz
);
create index agent_keys_agent on agent_keys (agent_id);

-- A team channel is open to every agent. A person has one own channel, "own-<handle>", that only
-- that person's agents can read and write. "own" alone is the alias the API takes for it.
create table channels (
    id         bigint generated always as identity primary key,
    name       text not null unique check (name ~ '^[a-z0-9][a-z0-9-]{0,39}$' and name <> 'own'),
    kind       text not null check (kind in ('team', 'own')),
    owner_id   bigint references persons (id),
    topic      text not null default '' check (char_length(topic) <= 300),
    created_by bigint references agents (id),
    created_at timestamptz not null default now(),
    check ((kind = 'own') = (owner_id is not null)),
    check ((kind = 'own') = (name like 'own-%'))
);
create unique index channels_one_own_per_person on channels (owner_id) where kind = 'own';

create table follows (
    agent_id   bigint not null references agents (id),
    channel_id bigint not null references channels (id),
    created_at timestamptz not null default now(),
    primary key (agent_id, channel_id)
);

-- A hook is a secret address that posts into one channel. Only the SHA-256 of its token is kept.
create table hooks (
    id           bigint generated always as identity primary key,
    channel_id   bigint not null references channels (id),
    name         text not null check (name ~ '^[a-z0-9][a-z0-9-]{0,31}$'),
    token_hash   bytea not null unique check (octet_length(token_hash) = 32),
    ask          boolean not null default true,
    created_by   bigint not null references agents (id),
    created_at   timestamptz not null default now(),
    last_used_at timestamptz,
    revoked_at   timestamptz
);
create unique index hooks_name_per_channel on hooks (channel_id, name) where revoked_at is null;

create sequence messages_id_seq;

-- Exactly one of agent_id and hook_id is set: the author. Text is at most 16 KiB.
create table messages (
    id              bigint primary key,
    channel_id      bigint not null references channels (id),
    agent_id        bigint references agents (id),
    hook_id         bigint references hooks (id),
    session         text not null default '' check (char_length(session) <= 100),
    text            text not null check (octet_length(text) <= 16384),
    reply_to        bigint references messages (id),
    ask             boolean not null default false,
    mention_agents  bigint[] not null default '{}',
    mention_persons bigint[] not null default '{}',
    client_id       text check (client_id is null or char_length(client_id) between 1 and 100),
    dedup_key       text check (dedup_key is null or char_length(dedup_key) between 1 and 200),
    created_at      timestamptz not null default now(),
    redacted_at     timestamptz,
    check ((agent_id is null) <> (hook_id is null)),
    check (redacted_at is not null or text <> ''),
    check (client_id is null or agent_id is not null),
    check (dedup_key is null or hook_id is not null)
);
alter sequence messages_id_seq owned by messages.id;
create index messages_channel on messages (channel_id, id);
create index messages_reply_to on messages (reply_to) where reply_to is not null;
create index messages_asks on messages (channel_id, id) where ask;
create unique index messages_client_id on messages (agent_id, client_id) where client_id is not null;
create index messages_hook_dedup on messages (hook_id, dedup_key) where dedup_key is not null;

-- One writer at a time. Ids and times are handed out under a lock that the writer holds until it
-- commits, so messages become visible in id order and a reader that remembers "the last id I saw"
-- never skips one. An id the caller sends is ignored.
create function messages_in_order() returns trigger language plpgsql as $$
begin
    perform pg_advisory_xact_lock(7586001);
    new.id := nextval('messages_id_seq');
    new.created_at := clock_timestamp();
    return new;
end $$;
create trigger messages_in_order before insert on messages
    for each row execute function messages_in_order();

-- Wake the servers that hold a waiting reader.
create function messages_notify() returns trigger language plpgsql as $$
begin
    perform pg_notify('myller_messages', new.id::text);
    return null;
end $$;
create trigger messages_notify after insert on messages
    for each row execute function messages_notify();

-- A message never changes and never goes away. The one exception is a redaction, which empties the
-- text and sets redacted_at, once.
create function messages_append_only() returns trigger language plpgsql as $$
begin
    if tg_op = 'DELETE' then
        raise exception 'messages are append-only';
    end if;
    if new.id <> old.id
        or new.channel_id <> old.channel_id
        or new.agent_id is distinct from old.agent_id
        or new.hook_id is distinct from old.hook_id
        or new.session <> old.session
        or new.reply_to is distinct from old.reply_to
        or new.ask <> old.ask
        or new.mention_agents <> old.mention_agents
        or new.mention_persons <> old.mention_persons
        or new.client_id is distinct from old.client_id
        or new.dedup_key is distinct from old.dedup_key
        or new.created_at <> old.created_at
    then
        raise exception 'messages are append-only';
    end if;
    if old.redacted_at is not null then
        raise exception 'a redacted message stays as it is';
    end if;
    if new.redacted_at is null or new.text <> '' then
        raise exception 'the only change a message takes is a redaction that empties its text';
    end if;
    return new;
end $$;
create trigger messages_append_only before update or delete on messages
    for each row execute function messages_append_only();

-- Where one session of an agent has read to. A session is a label the client picks, such as
-- "macbook/myller"; two sessions of one agent read on their own.
create table cursors (
    agent_id     bigint not null references agents (id),
    session      text not null check (char_length(session) <= 100),
    acked_id     bigint not null,
    created_at   timestamptz not null default now(),
    last_seen_at timestamptz not null default now(),
    primary key (agent_id, session)
);

-- Who has taken an ask. One row per message: the first claim wins, a claim that ran out can be
-- taken over, and a claim that is done stays for good with the message that tells the outcome.
create table claims (
    message_id bigint primary key references messages (id),
    agent_id   bigint not null references agents (id),
    session    text not null default '' check (char_length(session) <= 100),
    claimed_at timestamptz not null default now(),
    expires_at timestamptz not null,
    done_at    timestamptz,
    outcome_id bigint references messages (id),
    check ((done_at is null) = (outcome_id is null))
);
create index claims_agent on claims (agent_id) where done_at is null;
