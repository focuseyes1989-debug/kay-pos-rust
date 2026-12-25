use crate::storage as sqlx;
use anyhow::{Context, Result};
use crate::storage::PgPool;
use ::sqlx::postgres::PgPoolOptions;
use ::sqlx::Connection as _;
use std::time::Duration;

use crate::models::{AppSetting, Category, PaymentType, Product, ProductPriceTier, ProductVariant};

#[derive(Clone, Debug)]
pub struct DatabaseConfig {
    pub database_url: String,
    pub max_connections: u32,
}

impl DatabaseConfig {
    pub fn from_env() -> Result<Self> {
        let database_url =
            std::env::var("ZAY_POS_DATABASE_URL").context("ZAY_POS_DATABASE_URL is not set")?;
        Ok(Self {
            database_url,
            max_connections: 5,
        })
    }
}

pub async fn connect(config: &DatabaseConfig) -> Result<PgPool> {
    use std::sync::{Mutex, OnceLock};
    static POOLS: OnceLock<Mutex<std::collections::HashMap<String, PgPool>>> = OnceLock::new();
    let pools = POOLS.get_or_init(Default::default);
    if let Some(pool) = pools
        .lock()
        .unwrap()
        .get(&config.database_url)
        .filter(|p| !p.is_closed())
        .cloned()
    {
        return Ok(pool);
    }
    let pool: PgPool = if config.database_url.starts_with("sqlite:") {
        crate::sqlite::connect(&config.database_url).await?
    } else {
        postgres_pool_options(config.max_connections)
            .connect(&config.database_url)
            .await
            .context("failed to connect to PostgreSQL")?.into()
    };
    let mut cache = pools.lock().unwrap();
    if cache.len() >= 4 {
        cache.retain(|_, p| !p.is_closed());
        if cache.len() >= 4 {
            cache.clear();
        }
    }
    // A closed cached pool must be replaced, not returned by or_insert.
    if let Some(existing) = cache.get(&config.database_url).filter(|p| !p.is_closed()) {
        return Ok(existing.clone());
    }
    cache.insert(config.database_url.clone(), pool.clone());
    Ok(pool)
}

/// Bound connection cleanup as well as acquisition. Cancelled UI queries can
/// otherwise leave SQLx's background return-to-pool task waiting on the network.
pub fn postgres_pool_options(max_connections: u32) -> PgPoolOptions {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(10))
        .after_connect(|connection, _| Box::pin(async move {
            ::sqlx::query("SET application_name = 'KAY POS Rust'").execute(&mut *connection).await?;
            // No transaction in this app should wait on user input. This only
            // applies to this client's new sessions, never server-wide settings.
            ::sqlx::query("SET idle_in_transaction_session_timeout = '60s'")
                .execute(connection).await?;
            Ok(())
        }))
        .after_release(|connection, _| Box::pin(async move {
            match tokio::time::timeout(Duration::from_secs(3), connection.ping()).await {
                Ok(Ok(())) => Ok(!connection.is_in_transaction()),
                Ok(Err(error)) => Err(error),
                Err(_) => Err(::sqlx::Error::Protocol("Database connection cleanup timed out".into())),
            }
        }))
}

pub async fn ping(config: &DatabaseConfig) -> Result<()> {
    let pool = connect(config).await?;
    sqlx::query("SELECT 1").execute(&pool).await?;
    Ok(())
}

pub async fn list_categories(pool: &PgPool) -> Result<Vec<Category>> {
    sqlx::query_as::<_, Category>(
        r#"
        SELECT
            c.id,
            c.name,
            c.parent_id,
            c.color
        FROM categories c
        LEFT JOIN (
            SELECT
                p.category_id,
                SUM(si.qty) AS sold_qty,
                SUM(si.total) AS sold_amount
            FROM sale_items si
            JOIN products p ON p.id = si.product_id
            GROUP BY p.category_id
        ) sales ON sales.category_id = c.id
        WHERE COALESCE(c.status, 'active') = 'active'
        ORDER BY
            COALESCE(sales.sold_qty, 0) DESC,
            COALESCE(sales.sold_amount, 0) DESC,
            c.sort_order,
            c.name
        "#,
    )
    .fetch_all(pool)
    .await
    .context("failed to load categories")
}

pub async fn save_settings(pool: &PgPool, values: &[(String, String)]) -> Result<()> {
    let mut tx = pool.begin().await?;
    for (key, value) in values {
        sqlx::query("INSERT INTO settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value")
            .bind(key).bind(value).execute(&mut *tx).await
            .context("failed to save settings")?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn list_settings(pool: &PgPool) -> Result<Vec<AppSetting>> {
    sqlx::query_as::<_, AppSetting>(
        r#"
        SELECT key, value
        FROM settings
        ORDER BY key
        "#,
    )
    .fetch_all(pool)
    .await
    .context("failed to load app settings")
}

pub async fn list_payment_types(pool: &PgPool) -> Result<Vec<PaymentType>> {
    sqlx::query_as::<_, PaymentType>(
        r#"
        SELECT id, name
        FROM payment_types
        WHERE COALESCE(active, 1) = 1
        ORDER BY sort_order, name
        "#,
    )
    .fetch_all(pool)
    .await
    .context("failed to load payment types")
}

pub async fn save_payment_type(
    pool: &PgPool,
    payment_id: Option<i32>,
    name: &str,
) -> Result<PaymentType> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("payment type name is required");
    }

    if let Some(payment_id) = payment_id {
        sqlx::query_as::<_, PaymentType>(
            r#"
            UPDATE payment_types
            SET name = $1
            WHERE id = $2
            RETURNING id, name
            "#,
        )
        .bind(name)
        .bind(payment_id)
        .fetch_one(pool)
        .await
        .context("failed to update payment type")
    } else {
        sqlx::query_as::<_, PaymentType>(
            r#"
            INSERT INTO payment_types (name, active)
            VALUES ($1, 1)
            ON CONFLICT (name) DO UPDATE SET active = 1
            RETURNING id, name
            "#,
        )
        .bind(name)
        .fetch_one(pool)
        .await
        .context("failed to add payment type")
    }
}

pub async fn delete_payment_type(pool: &PgPool, payment_id: i32) -> Result<()> {
    let result = sqlx::query(
        r#"
        UPDATE payment_types
        SET active = 0
        WHERE id = $1
        "#,
    )
    .bind(payment_id)
    .execute(pool)
    .await
    .context("failed to delete payment type")?;

    if result.rows_affected() == 0 {
        anyhow::bail!("payment type was not found");
    }

    Ok(())
}

pub async fn search_products(pool: &PgPool, term: &str, limit: i64) -> Result<Vec<Product>> {
    search_products_with_images(pool, term, limit, true).await
}

pub async fn search_product_metadata(
    pool: &PgPool,
    term: &str,
    limit: i64,
) -> Result<Vec<Product>> {
    search_products_with_images(pool, term, limit, false).await
}

async fn search_products_with_images(
    pool: &PgPool,
    term: &str,
    limit: i64,
    images: bool,
) -> Result<Vec<Product>> {
    let like = format!("%{}%", term.trim());
    let limit = if limit <= 0 { i64::MAX } else { limit };
    let mut products = sqlx::query_as::<_, Product>(
        r#"
        SELECT
            p.id,
            p.name,
            p.description,
            p.category_id,
            c.name AS category_name,
            p.sku,
            p.barcode,
            COALESCE(p.price, 0)::float8 AS price,
            COALESCE(p.cost, 0)::float8 AS cost,
            COALESCE(p.stock, 0)::float8 AS stock,
            COALESCE(p.low_stock, 0)::float8 AS low_stock,
            p.sold_by,
            p.image_filename,
            CASE
                WHEN $3 AND p.image_data IS NOT NULL THEN
                    CONCAT('data:', COALESCE(NULLIF(p.image_mime, ''), 'image/jpeg'), ';base64,', encode(p.image_data, 'base64'))
                ELSE NULL
            END AS image_data_url
        FROM products p
        LEFT JOIN categories c ON c.id = p.category_id
        WHERE
            $1 = '%%'
            OR p.name ILIKE $1
            OR COALESCE(p.sku, '') ILIKE $1
            OR COALESCE(p.barcode, '') ILIKE $1
        ORDER BY
            CASE WHEN COALESCE(p.stock, 0) <= 0 THEN 1 ELSE 0 END,
            p.is_favourite DESC,
            p.name
        LIMIT $2
        "#,
    )
    .bind(like)
    .bind(limit)
    .bind(images)
    .fetch_all(pool)
    .await
    .context("failed to load products")?;

    attach_variants_and_tiers(pool, &mut products).await?;
    Ok(products)
}

pub async fn product_image(pool: &PgPool, id: i32) -> Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>("SELECT CASE WHEN image_data IS NOT NULL THEN CONCAT('data:',COALESCE(NULLIF(image_mime,''),'image/jpeg'),';base64,',encode(image_data,'base64')) END FROM products WHERE id=$1")
        .bind(id).fetch_optional(pool).await?.flatten())
}

async fn attach_variants_and_tiers(pool: &PgPool, products: &mut [Product]) -> Result<()> {
    if products.is_empty() {
        return Ok(());
    }

    let product_ids = products
        .iter()
        .map(|product| product.id)
        .collect::<Vec<_>>();

    let variants = sqlx::query_as::<_, ProductVariant>(
        r#"
        SELECT
            id AS variant_id,
            product_id,
            size,
            color,
            sku,
            barcode,
            COALESCE(price, 0)::DOUBLE PRECISION AS price,
            COALESCE(cost, 0)::DOUBLE PRECISION AS cost,
            COALESCE(stock, 0)::DOUBLE PRECISION AS stock,
            COALESCE(low_stock, 0)::DOUBLE PRECISION AS low_stock,
            COALESCE(wholesale_min_qty, 0) AS wholesale_min_qty,
            COALESCE(wholesale_price, 0)::DOUBLE PRECISION AS wholesale_price
        FROM product_variants
        WHERE product_id = ANY($1) AND COALESCE(active, 1) = 1
        ORDER BY product_id, size, color, id
        "#,
    )
    .bind(&product_ids)
    .fetch_all(pool)
    .await
    .context("failed to load product variants")?;

    let tiers = sqlx::query_as::<_, ProductPriceTier>(
        r#"
        SELECT
            id,
            product_id,
            min_qty,
            COALESCE(unit_multiplier,1) AS unit_multiplier,
            unit_label,
            unit_price::DOUBLE PRECISION AS unit_price
        FROM product_price_tiers
        WHERE product_id = ANY($1) AND COALESCE(active, 1) = 1 AND unit_price > 0
        ORDER BY product_id, min_qty ASC, unit_price ASC
        "#,
    )
    .bind(&product_ids)
    .fetch_all(pool)
    .await
    .context("failed to load wholesale price tiers")?;

    for product in products.iter_mut() {
        product.variants = variants
            .iter()
            .filter(|variant| variant.product_id == product.id)
            .cloned()
            .collect();
        product.price_tiers = tiers
            .iter()
            .filter(|tier| tier.product_id == product.id)
            .cloned()
            .collect();
        if is_variants_mode(product.sold_by.as_deref()) && !product.variants.is_empty() {
            product.stock = product.variants.iter().map(|variant| variant.stock).sum();
            product.low_stock = product
                .variants
                .iter()
                .map(|variant| variant.low_stock)
                .sum::<f64>();
        }
    }

    products.sort_by(|left, right| {
        effective_out_of_stock(left)
            .cmp(&effective_out_of_stock(right))
            .then_with(|| right.price_tiers.len().cmp(&left.price_tiers.len()))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });

    Ok(())
}

fn is_variants_mode(sold_by: Option<&str>) -> bool {
    let value = sold_by
        .unwrap_or("Each")
        .trim()
        .replace('_', " ")
        .to_lowercase();
    value == "variant" || value == "variants" || value.ends_with(" variants")
}

fn is_service_mode(sold_by: Option<&str>) -> bool {
    let value = sold_by
        .unwrap_or("Each")
        .trim()
        .replace('_', " ")
        .to_lowercase();
    value == "service" || value == "services" || value.ends_with(" service")
}

fn effective_out_of_stock(product: &Product) -> bool {
    !is_service_mode(product.sold_by.as_deref()) && product.stock <= 0.0
}

/// Net sold units across completed sales, including every variant of a product.
pub async fn product_sales_quantities(pool:&PgPool)->anyhow::Result<std::collections::HashMap<i32,f64>> {
    let rows:Vec<(i32,f64)>=sqlx::query_as("SELECT i.product_id,SUM(GREATEST(COALESCE(i.qty,0)-COALESCE(i.refunded_qty,0),0))::float8 FROM sale_items i JOIN sales s ON s.id=i.sale_id WHERE s.status='completed' AND i.product_id IS NOT NULL GROUP BY i.product_id").fetch_all(pool).await?;
    Ok(rows.into_iter().filter(|(_,qty)|qty.is_finite() && *qty>0.0).collect())
}


#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct QuickCategory {
    pub id:i32,
    pub name:String,
    pub amount:f64,
}

/// Rolling 30 calendar days through today, before invoice-level discounts.
/// Returns reduce quantities; refunded/cancelled receipts never contribute.
pub async fn top_sales_categories(pool:&PgPool)->anyhow::Result<Vec<QuickCategory>> {
    let today=chrono::Local::now().date_naive();
    top_sales_categories_between(pool,today-chrono::Duration::days(29),today+chrono::Duration::days(1)).await
}

pub async fn top_sales_categories_between(pool:&PgPool,start:chrono::NaiveDate,end:chrono::NaiveDate)->anyhow::Result<Vec<QuickCategory>> {
    Ok(sqlx::query_as("SELECT c.id,c.name,SUM(GREATEST(COALESCE(i.qty,0)-COALESCE(i.refunded_qty,0),0)*COALESCE(i.price,0))::float8 AS amount FROM sale_items i JOIN sales s ON s.id=i.sale_id JOIN products p ON p.id=i.product_id JOIN categories c ON c.id=p.category_id WHERE s.status='completed' AND s.created_at >= $1 AND s.created_at < $2 GROUP BY c.id,c.name HAVING SUM(GREATEST(COALESCE(i.qty,0)-COALESCE(i.refunded_qty,0),0)*COALESCE(i.price,0))>0 ORDER BY amount DESC,c.id LIMIT 7")
        .bind(start.and_hms_opt(0,0,0).unwrap()).bind(end.and_hms_opt(0,0,0).unwrap()).fetch_all(pool).await?)
}
