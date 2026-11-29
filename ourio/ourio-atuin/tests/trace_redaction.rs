//! Dedicated integration test installing a global `Level::TRACE` subscriber so
//! `sqlx-sqlite`'s background worker thread is also captured, proving
//! `EmbeddedAtuinReader::search` emits zero occurrences of a synthetic secret (F3).

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atuin_client::database::{Context, DbSearchMode, OptFilters, Sqlite};
use atuin_client::history::History;
use atuin_client::settings::FilterMode;
use ourio_atuin::reader::EmbeddedAtuinReader;
use tempfile::tempdir;
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone, Default)]
struct GlobalBuf(Arc<Mutex<Vec<u8>>>);

struct GlobalWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for GlobalWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut guard = self.0.lock().expect("lock trace buffer");
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for GlobalBuf {
    type Writer = GlobalWriter;

    fn make_writer(&'a self) -> Self::Writer {
        GlobalWriter(Arc::clone(&self.0))
    }
}

#[tokio::test]
async fn global_trace_subscriber_captures_zero_secret_logs_from_embedded_search() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("history.db");
    let synthetic_secret = "OURIO_GLOBAL_TRACE_SECRET_774411";

    // Seed synthetic DB before installing global TRACE subscriber.
    {
        let db = Sqlite::new(&db_path, Duration::from_secs(5))
            .await
            .expect("seed db");
        let mut h: History = History::capture()
            .timestamp(jiff::Timestamp::now())
            .command(format!("export API_TOKEN={synthetic_secret}"))
            .cwd("/tmp/trace-redaction")
            .build()
            .into();
        h.session = "sess-trace".to_owned();
        db.save(&h).await.expect("save secret");
    }

    let buf = GlobalBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(buf.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).expect("install global TRACE subscriber");

    let reader = EmbeddedAtuinReader::open(&db_path, Duration::from_secs(5))
        .await
        .expect("open strictly read-only embedded reader");
    let ctx = Context {
        session: "sess-trace".to_owned(),
        cwd: "/tmp/trace-redaction".to_owned(),
        cmd_origin: Default::default(),
        host_id: "synthetic-host".to_owned(),
        vcs_root: None,
    };
    let rows = reader
        .search(
            DbSearchMode::FullText,
            FilterMode::Global,
            &ctx,
            synthetic_secret,
            OptFilters::default(),
        )
        .await
        .expect("embedded search");
    assert_eq!(rows.len(), 1);
    assert!(rows[0].command.contains(synthetic_secret));

    let logs = String::from_utf8(buf.0.lock().expect("lock").clone()).expect("utf8 logs");
    assert!(
        !logs.contains(synthetic_secret),
        "global TRACE logs (including sqlx worker thread) leaked synthetic secret:\n{logs}"
    );
}
