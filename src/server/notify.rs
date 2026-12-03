//! One Postgres `LISTEN` per process. Each notification on `myller_messages` wakes every `wait`
//! this process holds; the waiters then look in the database themselves.

use std::time::Duration;

use sqlx::postgres::PgListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::state::stopped;

/// The channel the `messages_notify` trigger sends on.
pub const CHANNEL: &str = "myller_messages";

/// Connects and starts listening. `start` calls this before it returns, so no message posted
/// after the server is up can slip past the waiters. The listener has a connection of its own,
/// outside the pool that serves requests, and opens a new one when that drops.
pub async fn listen(database_url: &str) -> Result<PgListener, sqlx::Error> {
    let mut listener = PgListener::connect(database_url).await?;
    listener.listen(CHANNEL).await?;
    Ok(listener)
}

/// Runs until `shutdown` turns true.
pub fn spawn(
    mut listener: PgListener,
    wake: watch::Sender<u64>,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = stopped(&mut shutdown) => break,
                got = listener.try_recv() => match got {
                    Ok(Some(_)) => bump(&wake),
                    Ok(None) => {
                        // The connection dropped and notifications may be lost: wake everyone
                        // so they look again. The next call connects anew.
                        tracing::warn!("lost the LISTEN connection; connecting again");
                        bump(&wake);
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "LISTEN failed; trying again in 1 s");
                        bump(&wake);
                        tokio::select! {
                            () = stopped(&mut shutdown) => break,
                            () = tokio::time::sleep(Duration::from_secs(1)) => {}
                        }
                    }
                },
            }
        }
    })
}

fn bump(wake: &watch::Sender<u64>) {
    wake.send_modify(|n| *n = n.wrapping_add(1));
}
