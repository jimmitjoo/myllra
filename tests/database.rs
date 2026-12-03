//! The guards in the schema hold even for SQL that skips the server.

mod common;

use common::TestServer;

/// A message by `fredrik-a`, straight into the database. Returns its id.
async fn insert_message(srv: &TestServer, text: &str) -> i64 {
    sqlx::query_scalar(
        "insert into messages (channel_id, agent_id, text)
         select c.id, a.id, $1 from channels c, agents a
          where c.name = 'own-fredrik' and a.handle = 'fredrik-a'
         returning id",
    )
    .bind(text)
    .fetch_one(&srv.pool)
    .await
    .expect("insert a message")
}

#[tokio::test]
async fn a_message_cannot_be_changed_or_deleted() {
    let srv = TestServer::start().await;
    srv.person_with_agent("fredrik", "fredrik-a").await;
    let id = insert_message(&srv, "keep me").await;

    let update = sqlx::query("update messages set text = 'changed' where id = $1")
        .bind(id)
        .execute(&srv.pool)
        .await;
    assert!(update.is_err(), "an update of the text went through");
    let delete = sqlx::query("delete from messages where id = $1")
        .bind(id)
        .execute(&srv.pool)
        .await;
    assert!(delete.is_err(), "a delete went through");
    let ask = sqlx::query("update messages set ask = true where id = $1")
        .bind(id)
        .execute(&srv.pool)
        .await;
    assert!(ask.is_err(), "an update of ask went through");

    let text: String = sqlx::query_scalar("select text from messages where id = $1")
        .bind(id)
        .fetch_one(&srv.pool)
        .await
        .unwrap();
    assert_eq!(text, "keep me");
}

#[tokio::test]
async fn a_redaction_is_the_one_change_and_happens_once() {
    let srv = TestServer::start().await;
    srv.person_with_agent("fredrik", "fredrik-a").await;
    let id = insert_message(&srv, "oops").await;
    sqlx::query("update messages set text = '', redacted_at = now() where id = $1")
        .bind(id)
        .execute(&srv.pool)
        .await
        .expect("a redaction is allowed");
    let again = sqlx::query("update messages set text = '', redacted_at = now() where id = $1")
        .bind(id)
        .execute(&srv.pool)
        .await;
    assert!(again.is_err(), "a second redaction went through");
}

#[tokio::test]
async fn the_database_picks_the_id() {
    let srv = TestServer::start().await;
    srv.person_with_agent("fredrik", "fredrik-a").await;
    let first = insert_message(&srv, "one").await;
    let chosen: i64 = sqlx::query_scalar(
        "insert into messages (id, channel_id, agent_id, text)
         select 424242, c.id, a.id, 'two' from channels c, agents a
          where c.name = 'own-fredrik' and a.handle = 'fredrik-a'
         returning id",
    )
    .fetch_one(&srv.pool)
    .await
    .unwrap();
    assert_ne!(chosen, 424_242);
    assert!(chosen > first);
}
