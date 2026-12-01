#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // file tes
//! Inspektur PostgreSQL ke database sungguhan (database sementara `#[sqlx::test]`).

use opskit_core::pg::{Inspector, PgError, QueryOrder};
use sqlx::PgPool;

async fn seed(pool: &PgPool) {
    sqlx::raw_sql(
        "CREATE SCHEMA app;
         CREATE TABLE app.items (id int PRIMARY KEY, name text NOT NULL);
         CREATE INDEX items_name ON app.items (name);
         INSERT INTO app.items SELECT g, 'item ' || g FROM generate_series(1, 2000) g;
         ANALYZE app.items;",
    )
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn reports_run_on_a_plain_database(pool: PgPool) {
    seed(&pool).await;
    let i = Inspector::from_pool(pool);
    let o = i.overview().await.unwrap();
    assert!(o.size_bytes > 0);
    let tables = i.tables(&["app".to_owned()]).await.unwrap();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].name, "items");
    let indexes = i.indexes(&["app".to_owned()]).await.unwrap();
    assert!(indexes.iter().any(|x| x.name == "items_name" && x.unused));
    assert!(
        indexes.iter().any(|x| x.is_primary && !x.unused),
        "PK tidak pernah ditandai"
    );
    i.cache_and_connections().await.unwrap();
    i.activity().await.unwrap();
    assert!(i.locks().await.unwrap().is_empty());
}

#[sqlx::test(migrations = false)]
async fn query_stats_explain_why_they_are_unavailable(pool: PgPool) {
    let i = Inspector::from_pool(pool);
    let o = i.overview().await.unwrap();
    let res = i.top_queries(QueryOrder::Total, 10, 100.0).await;
    if !o.statements_installed {
        match res {
            Err(PgError::Unavailable { fix, .. }) => assert!(fix.contains("opskit")),
            other => panic!("harus Unavailable, dapat {other:?}"),
        }
    }
}

#[sqlx::test(migrations = false)]
async fn explain_analyzes_reads_and_never_writes(pool: PgPool) {
    seed(&pool).await;
    let i = Inspector::from_pool(pool.clone());
    let e = i
        .explain("SELECT * FROM app.items WHERE name = 'item 7'", true)
        .await
        .unwrap();
    assert!(e.analyzed);
    assert!(e.execution_ms.is_some());
    assert!(!e.nodes.is_empty());

    let generic = i
        .explain("SELECT * FROM app.items WHERE id = $1", true)
        .await
        .unwrap();
    assert!(!generic.analyzed, "query berparameter memakai GENERIC_PLAN");

    assert!(matches!(
        i.explain("DELETE FROM app.items", true).await,
        Err(PgError::NotReadOnly(_))
    ));
    // Fungsi yang menulis di dalam SELECT ditolak oleh transaksi READ ONLY.
    sqlx::raw_sql(
        "CREATE FUNCTION app.wipe() RETURNS int LANGUAGE sql AS 'DELETE FROM app.items RETURNING 1';",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(i.explain("SELECT app.wipe()", true).await.is_err());
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM app.items")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 2000);
}
