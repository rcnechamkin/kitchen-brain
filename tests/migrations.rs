//! 0041 must survive a rollback: the previous image won't start while its row is in `_sqlx_migrations`, so rolling
//! back deletes the row (the column stays), and rolling forward runs the file again.

use sqlx::PgPool;

#[sqlx::test]
async fn migration_0041_runs_again_after_a_rollback(pool: PgPool) {
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = 41").execute(&pool).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.expect("roll forward");
}

#[sqlx::test]
async fn a_newer_database_does_not_stop_this_build(pool: PgPool) {
    sqlx::query("INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (9000, 'later', true, ''::bytea, 0)")
        .execute(&pool)
        .await
        .unwrap();
    kitchen_brain::migrate(&pool).await.expect("an older build starts on a newer database");
}
