use crate::storage as sqlx;
use anyhow::{ensure, Context, Result};
use sqlx::PgPool;

#[derive(Clone, Debug, Default, PartialEq, sqlx::FromRow)]
pub struct Customer {
    pub id: i32,
    pub name: String,
    pub phone: String,
    pub email: String,
    pub address: String,
    pub remarks: String,
    pub total_visit: i32,
    pub total_spent: f64,
    pub points: i32,
    pub credit_limit: f64,
    pub current_balance: f64,
    pub archived: bool,
}

pub async fn list(pool: &PgPool) -> Result<Vec<Customer>> {
    list_by_status(pool,false).await
}

pub async fn list_by_status(pool:&PgPool,archived:bool)->Result<Vec<Customer>> {
    ensure_schema(pool).await?;
    sqlx::query_as("SELECT id, name, COALESCE(phone,'') AS phone, COALESCE(email,'') AS email, COALESCE(address,'') AS address, COALESCE(to_jsonb(c)->>'remarks','') AS remarks, COALESCE(total_visit,0)::int AS total_visit, COALESCE(total_spent,0)::float8 AS total_spent, COALESCE(points,0)::int AS points, COALESCE(credit_limit,0)::float8 AS credit_limit, COALESCE(current_balance,0)::float8 AS current_balance,EXISTS(SELECT 1 FROM rust_customer_archive a WHERE a.customer_id=c.id) AS archived FROM customers c WHERE EXISTS(SELECT 1 FROM rust_customer_archive a WHERE a.customer_id=c.id)=$1 ORDER BY lower(name), id")
        .bind(archived).fetch_all(pool).await.context("Could not load customers")
}

pub const ARCHIVE_SCHEMA:&str=include_str!("../../../migrations/customer-archive.sql");
pub async fn ensure_schema(pool:&PgPool)->Result<()> {
    let exists:bool=sqlx::query_scalar("SELECT to_regclass('rust_customer_archive') IS NOT NULL").fetch_one(pool).await?;
    if exists{return Ok(());}
    let mut tx=pool.begin().await?;
    sqlx::query("LOCK TABLE customers IN SHARE ROW EXCLUSIVE MODE").execute(&mut *tx).await?;
    sqlx::raw_sql(ARCHIVE_SCHEMA).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Caller holds the customer row lock. A committed checkout retry returns its
/// existing receipt before this guard, preserving recovery and historical links.
pub(crate) async fn require_active(connection:&mut sqlx::PgConnection,customer:i32)->Result<()> {
    let archived:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM rust_customer_archive WHERE customer_id=$1)").bind(customer).fetch_one(connection).await?;
    ensure!(!archived,"This customer is archived. Restore the customer or select another customer before making a new sale");
    Ok(())
}

pub async fn set_archived(pool:&PgPool,actor:&crate::auth::Session,customer:i32,archived:bool)->Result<()> {
    ensure_schema(pool).await?;
    let mut tx=pool.begin().await?;
    actor.authorize(&mut tx,crate::auth::Permission::Manage).await?;
    sqlx::query_scalar::<_,i32>("SELECT id FROM customers WHERE id=$1 FOR UPDATE").bind(customer).fetch_optional(&mut *tx).await?.context("Customer no longer exists. Refresh the list")?;
    if archived {
        sqlx::query("INSERT INTO rust_customer_archive(customer_id,archived_by) VALUES($1,$2) ON CONFLICT(customer_id) DO NOTHING").bind(customer).bind(actor.username()).execute(&mut *tx).await?;
    } else {
        sqlx::query("DELETE FROM rust_customer_archive WHERE customer_id=$1").bind(customer).execute(&mut *tx).await?;
    }
    crate::activity::record(&mut tx,actor,if archived{"rust.customer.archive"}else{"rust.customer.restore"},&format!("customer_id={customer}")).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn save(pool: &PgPool, customer: &Customer) -> Result<()> {
    ensure!(
        !customer.name.trim().is_empty(),
        "Customer name is required"
    );
    ensure!(
        customer.credit_limit.is_finite() && customer.credit_limit >= 0.0,
        "Credit limit must be a non-negative number"
    );
    let result = if customer.id == 0 {
        sqlx::query("INSERT INTO customers (name, phone, email, address, remarks, credit_limit, total_visit, total_spent, points, current_balance) VALUES ($1,$2,$3,$4,$5,$6,0,0,0,0)")
            .bind(customer.name.trim()).bind(customer.phone.trim()).bind(customer.email.trim()).bind(customer.address.trim()).bind(&customer.remarks).bind(customer.credit_limit).execute(pool).await
    } else {
        sqlx::query("UPDATE customers SET name=$1, phone=$2, email=$3, address=$4, remarks=$5, credit_limit=$6 WHERE id=$7")
            .bind(customer.name.trim()).bind(customer.phone.trim()).bind(customer.email.trim()).bind(customer.address.trim()).bind(&customer.remarks).bind(customer.credit_limit).bind(customer.id).execute(pool).await
    }.context("Could not save customer")?;
    ensure!(
        result.rows_affected() == 1,
        "Customer no longer exists. Refresh the list."
    );
    Ok(())
}
