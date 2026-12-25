use anyhow::{ensure, Result};
use pos_core::{catalog, db, storage as s, Product};
use sqlx::postgres::PgConnectOptions;
use std::{str::FromStr, time::Duration};

fn product(name: &str) -> Product {
    serde_json::from_value(serde_json::json!({
        "id":0,"name":name,"sku":name,"price":1000.0,"cost":400.0,
        "stock":0.0,"low_stock":2.0,"sold_by":"Each","variants":[],"price_tiers":[]
    })).unwrap()
}

#[tokio::test]
#[ignore = "requires isolated CATALOG_TEST_DATABASE_URL at 127.0.0.1:55487"]
async fn product_failures_and_cancelled_transactions_release_single_connection() -> Result<()> {
    let url = std::env::var("CATALOG_TEST_DATABASE_URL")?;
    ensure!(url.contains("127.0.0.1:55487/"), "Use isolated local test server");
    let owner = sqlx::PgPool::connect(&url).await?;
    let schema = format!("product_connections_{}", pos_core::auth::new_request_id().replace("RUST-", ""));
    sqlx::query(&format!("CREATE SCHEMA {schema}")).execute(&owner).await?;
    let options = PgConnectOptions::from_str(&url)?.options([("search_path", schema.as_str())]);
    let native = db::postgres_pool_options(1).connect_with(options).await?;
    let pool: s::Pool = native.clone().into();
    s::raw_sql(r#"
        CREATE TABLE categories(id int PRIMARY KEY,name text);
        CREATE TABLE products(id serial PRIMARY KEY,name text,description text,
            category_id int,category text,sku text UNIQUE,barcode text,price float8,
            cost float8,low_stock float8,sold_by text,stock float8,
            image_filename text,image_data bytea,image_mime text,is_favourite int DEFAULT 0);
        CREATE TABLE product_variants(id serial PRIMARY KEY,product_id int,
            size text,color text,sku text UNIQUE,barcode text,price float8,cost float8,
            stock int,low_stock float8,wholesale_min_qty int,wholesale_price float8,active int);
        CREATE TABLE product_price_tiers(id serial PRIMARY KEY,product_id int,
            min_qty int,unit_multiplier int,unit_label text,unit_price float8,active int);
        INSERT INTO products(name,sku,price,cost,stock,sold_by) VALUES('Existing','EXISTING',1000,400,17,'Each');
        INSERT INTO product_variants(product_id,sku,stock,active) VALUES(1,'DUPLICATE-VARIANT',0,1);
    "#).execute(&pool).await?;

    let image_bytes = vec![137,80,78,71,13,10,26,10];
    let image = catalog::ProductImage::from_bytes("one.png".into(), image_bytes.clone())?;
    // A late variant constraint failure follows parent/image writes. All must roll back.
    for index in 0..8 {
        let mut broken = product(&format!("Failure-{index}"));
        broken.sold_by = Some("Variants".into());
        broken.variants = serde_json::from_value(serde_json::json!([{
            "variant_id":0,"product_id":0,"sku":"DUPLICATE-VARIANT","price":1000.0,
            "cost":400.0,"stock":0.0,"low_stock":0.0,"wholesale_min_qty":0,"wholesale_price":0.0
        }]))?;
        let error = catalog::save_with_image(&pool, &broken, Some(&image)).await.unwrap_err();
        ensure!(format!("{error:#}").contains("rolled back"));
        let count: i64 = s::query_scalar("SELECT count(*) FROM products WHERE name LIKE 'Failure-%'").fetch_one(&pool).await?;
        assert_eq!(count, 0);
    }
    // Successful image save/edit preserves existing stock and unrelated records.
    let mut good = product("New-product");
    catalog::save_with_image(&pool, &good, Some(&image)).await?;
    good.id = s::query_scalar("SELECT id FROM products WHERE sku='New-product'").fetch_one(&pool).await?;
    s::query("UPDATE products SET stock=9 WHERE id=$1").bind(good.id).execute(&pool).await?;
    good.name = "Edited product".into();
    catalog::save(&pool, &good).await?;
    let row: (f64, Vec<u8>, String) = s::query_as("SELECT stock,image_data,name FROM products WHERE id=$1").bind(good.id).fetch_one(&pool).await?;
    assert_eq!(row, (9.0, image_bytes, "Edited product".into()));
    let stock: f64 = s::query_scalar("SELECT stock FROM products WHERE sku='EXISTING'").fetch_one(&pool).await?;
    assert_eq!(stock,17.0);

    // Cancellation during a slow query must not monopolize the only connection.
    let cancelled = tokio::time::timeout(Duration::from_millis(150), async {
        let mut tx = pool.begin().await?;
        s::query("INSERT INTO products(name,sku) VALUES('Cancelled','CANCELLED')").execute(&mut *tx).await?;
        s::query("SELECT pg_sleep(30)").execute(&mut *tx).await?;
        tx.commit().await
    }).await;
    assert!(cancelled.is_err());
    tokio::time::timeout(Duration::from_secs(8), catalog::save(&pool, &product("After-cancellation"))).await??;
    let count: i64 = s::query_scalar("SELECT count(*) FROM products WHERE sku='CANCELLED'").fetch_one(&pool).await?;
    assert_eq!(count,0);

    // Lock contention fails within the product deadline and leaves no partial update.
    let mut blocker = owner.begin().await?;
    sqlx::query(&format!("UPDATE {schema}.products SET name=name WHERE id=$1")).bind(good.id).execute(&mut *blocker).await?;
    good.name = "Must not persist".into();
    let error = tokio::time::timeout(Duration::from_secs(8),catalog::save(&pool,&good)).await?.unwrap_err();
    ensure!(format!("{error:#}").contains("lock timeout"));
    blocker.rollback().await?;
    let name: String = s::query_scalar("SELECT name FROM products WHERE id=$1").bind(good.id).fetch_one(&pool).await?;
    assert_eq!(name,"Edited product");
    catalog::save(&pool,&product("After-lock" )).await?;
    // SET LOCAL deadlines must not leak into unrelated reporting/import work.
    let statement_timeout: String = s::query_scalar("SHOW statement_timeout").fetch_one(&pool).await?;
    let lock_timeout: String = s::query_scalar("SHOW lock_timeout").fetch_one(&pool).await?;
    assert_eq!(statement_timeout,"0");
    assert_eq!(lock_timeout,"0");
    let idle_transactions: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_stat_activity WHERE application_name='KAY POS Rust' AND state LIKE 'idle in transaction%'").fetch_one(&owner).await?;
    assert_eq!(idle_transactions,0);
    pool.close().await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE")).execute(&owner).await?;
    owner.close().await;
    Ok(())
}

#[tokio::test]
async fn closing_a_cached_standalone_pool_allows_reconnect_without_losing_data() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let config = db::DatabaseConfig {
        database_url:format!("sqlite://{}",directory.path().join("reconnect.db").display()),
        max_connections:1,
    };
    let pool=db::connect(&config).await?;
    s::query("INSERT INTO products(name,sku,price,cost,stock,sold_by) VALUES('Retained','RETAINED',100,40,7,'Each')").execute(&pool).await?;
    pool.close().await;
    let reopened=db::connect(&config).await?;
    assert!(!reopened.is_closed());
    let stock:f64=s::query_scalar("SELECT stock FROM products WHERE sku='RETAINED'").fetch_one(&reopened).await?;
    assert_eq!(stock,7.0);
    catalog::save(&reopened,&product("After-reconnect")).await?;
    reopened.close().await;
    Ok(())
}
