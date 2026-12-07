use anyhow::{Context, Result};
use common::{
    bootstrap_model::index::IndexMetadata,
    query::{IndexRange, Order, Query},
    runtime::new_unlimited_rate_limiter,
    shutdown::ShutdownSignal,
    types::IndexName,
    virtual_system_mapping::VirtualSystemMapping,
};
use database::{
    Database, IndexModel, Transaction, UserFacingModel, WriteSource,
    query::{DeveloperQuery, TableFilter},
};
use indexing::index_cache::IndexCache;
use runtime::prod::ProdRuntime;
use search::searcher::SearcherStub;
use sqlite::SqlitePersistence;
use std::{collections::BTreeMap, sync::Arc};
use value::{
    ConvexObject, ConvexValue, DeveloperDocumentId, FieldPath, TableName, TableNamespace, obj,
};

const NS: TableNamespace = TableNamespace::Global;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Row {
    id: DeveloperDocumentId,
    x: i64,
    y: i64,
    revision: i64,
}
fn body(x: i64, y: i64, revision: i64) -> Result<ConvexObject> {
    let payload = "this is an independently packed document field ".repeat(24);
    Ok(
        obj!("x" => x, "y" => y, "revision" => revision, "payload" => payload, "nested" => {"tags" => ["red", "blue"]})?,
    )
}
fn indexes(table: &TableName) -> Result<[IndexName; 4]> {
    Ok([
        IndexName::by_id(table.clone()),
        IndexName::by_creation_time(table.clone()),
        IndexName::new(table.clone(), common::types::IndexDescriptor::new("by_x")?)?,
        IndexName::new(table.clone(), common::types::IndexDescriptor::new("by_y")?)?,
    ])
}
async fn expect(
    tx: &mut Transaction<ProdRuntime>,
    table: &TableName,
    rows: &[Row],
    visited: &mut usize,
) -> Result<()> {
    let by_id: BTreeMap<_, _> = rows.iter().map(|r| (r.id, r)).collect();
    for (i, name) in indexes(table)?.into_iter().enumerate() {
        for order in [Order::Asc, Order::Desc] {
            let mut query = DeveloperQuery::new(
                tx,
                NS,
                Query::index_range(IndexRange {
                    index_name: name.clone(),
                    range: vec![],
                    order,
                }),
                TableFilter::IncludePrivateSystemTables,
            )?;
            let mut got = Vec::new();
            while let Some(doc) = query.next(tx, Some(1)).await? {
                let expected = by_id.get(&doc.id()).context("unexpected indexed row")?;
                let body = body(expected.x, expected.y, expected.revision)?;
                for (name, value) in body.iter() {
                    anyhow::ensure!(
                        doc.value().get(name) == Some(value),
                        "payload mismatch at field {name}, index {i}"
                    );
                }
                got.push(doc.id());
            }
            let mut want = rows.to_vec();
            match i {
                0 => want.sort_by_key(|r| r.id),
                1 => {}
                2 => want.sort_by_key(|r| r.x),
                3 => want.sort_by_key(|r| r.y),
                _ => unreachable!(),
            }
            if matches!(order, Order::Desc) {
                want.reverse();
            }
            assert_eq!(
                got,
                want.iter().map(|r| r.id).collect::<Vec<_>>(),
                "wrong order for {name:?} {order:?}"
            );
            *visited += 1;
        }
    }
    for row in rows {
        let got = UserFacingModel::new(tx, NS)
            .get_with_ts(row.id, None)
            .await?
            .context("point read missing")?
            .0;
        assert_eq!(got.id(), row.id);
        assert_eq!(
            got.value().get_path(&"revision".parse::<FieldPath>()?),
            Some(&ConvexValue::Int64(row.revision))
        );
    }
    Ok(())
}
async fn run(runtime: ProdRuntime) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("database.sqlite3");
    let (deleted_tablet_sender, _deleted) = tokio::sync::mpsc::channel(100);
    let db = Database::load(
        Arc::new(SqlitePersistence::new(path.to_str().unwrap())?),
        runtime.clone(),
        Arc::new(SearcherStub),
        ShutdownSignal::panic(),
        VirtualSystemMapping::default(),
        IndexCache::new(8 << 20).new_handle(),
        Arc::new(new_unlimited_rate_limiter(runtime)),
        deleted_tablet_sender,
        "txn_replay".to_owned(),
    )
    .await
    .context("open database")?;
    let table: TableName = "messages".parse()?;
    let mut tx = db.begin_system().await?;
    let names = indexes(&table)?;
    for (name, field) in names[2..].iter().zip(["x", "y"]) {
        let spec = IndexMetadata::new_enabled(name.clone(), vec![field.parse()?].try_into()?);
        IndexModel::new(&mut tx)
            .add_application_index(NS, spec)
            .await
            .context("register secondary index")?;
    }
    db.commit(tx, WriteSource::system("register indexes"))
        .await?;
    let mut visited = 0;
    let mut tx = db.begin_system().await?;
    expect(&mut tx, &table, &[], &mut visited)
        .await
        .context("empty table")?;
    let a = UserFacingModel::new(&mut tx, NS)
        .insert(table.clone(), body(3, 2, 1)?)
        .await?;
    let a1 = Row {
        id: a,
        x: 3,
        y: 2,
        revision: 1,
    };
    let b = UserFacingModel::new(&mut tx, NS)
        .insert(table.clone(), body(1, 4, 2)?)
        .await?;
    let b1 = Row {
        id: b,
        x: 1,
        y: 4,
        revision: 2,
    };
    expect(&mut tx, &table, &[a1, b1], &mut visited)
        .await
        .context("pending insertions")?;
    db.commit(tx, WriteSource::system("insert rows")).await?;
    let mut tx = db.begin_system().await?;
    expect(&mut tx, &table, &[a1, b1], &mut visited)
        .await
        .context("committed inserts")?;
    UserFacingModel::new(&mut tx, NS)
        .replace(a, body(0, 9, 3)?)
        .await?;
    let a2 = Row {
        id: a,
        x: 0,
        y: 9,
        revision: 3,
    };
    expect(&mut tx, &table, &[a2, b1], &mut visited)
        .await
        .context("moved keys")?;
    UserFacingModel::new(&mut tx, NS)
        .replace(b, body(1, 4, 4)?)
        .await?;
    let b2 = Row {
        id: b,
        x: 1,
        y: 4,
        revision: 4,
    };
    expect(&mut tx, &table, &[a2, b2], &mut visited)
        .await
        .context("unchanged keys")?;
    let savepoint = tx.begin_subtransaction();
    UserFacingModel::new(&mut tx, NS).delete(b).await?;
    assert!(
        UserFacingModel::new(&mut tx, NS)
            .get_with_ts(b, None)
            .await?
            .is_none()
    );
    expect(&mut tx, &table, &[a2], &mut visited)
        .await
        .context("pending delete")?;
    tx.rollback_subtransaction(savepoint)?;
    expect(&mut tx, &table, &[a2, b2], &mut visited)
        .await
        .context("rolled back pending delete")?;
    db.commit(tx, WriteSource::system("move and replace rows"))
        .await?;
    let mut tx = db.begin_system().await?;
    expect(&mut tx, &table, &[a2, b2], &mut visited)
        .await
        .context("committed move")?;
    UserFacingModel::new(&mut tx, NS).delete(a).await?;
    expect(&mut tx, &table, &[b2], &mut visited)
        .await
        .context("pending delete before commit")?;
    db.commit(tx, WriteSource::system("delete row")).await?;
    let mut tx = db.begin_system().await?;
    expect(&mut tx, &table, &[b2], &mut visited)
        .await
        .context("committed delete")?;
    assert!(
        UserFacingModel::new(&mut tx, NS)
            .get_with_ts(a, None)
            .await?
            .is_none()
    );
    drop(tx);
    db.shutdown().await?;
    println!(
        "SQLite transaction replay passed: {visited} ordered index scans, including persisted rows, pending writes, key moves, unchanged keys, tombstones and rollback."
    );
    Ok(())
}
fn main() -> Result<()> {
    let tokio = ProdRuntime::init_tokio()?;
    let runtime = ProdRuntime::new(&tokio);
    runtime
        .clone()
        .block_on("transaction-index-replay", run(runtime))
}
