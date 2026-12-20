use crate::storage as sqlx;
use anyhow::{ensure, Result};
use chrono::NaiveDate;
use sqlx::PgPool;

#[derive(Clone, Default, sqlx::FromRow)]
pub struct SummaryRow {
    pub label: String,
    pub receipts: i64,
    pub sales: f64,
    pub gross: f64,
    pub discount: f64,
    pub cost: f64,
    pub refunds: f64,
    pub estimated: i64,
}
#[derive(Clone, Default)]
pub struct Summary {
    pub received_at_checkout: f64,
    pub credit_collections: Vec<CreditCollectionRow>,
    pub daily: Vec<SummaryRow>,
    pub payments: Vec<SummaryRow>,
    pub groups: Vec<Vec<GroupRow>>,
    pub group_receipts: Vec<i64>,
    pub expenses: Vec<ExpenseRow>,
    pub location_groups: Vec<LocationGroup>,
}
#[derive(Clone, Default, sqlx::FromRow)]
pub struct CreditCollectionRow {
    pub label: String,
    pub records: i64,
    pub amount: f64,
}
impl Summary {
    pub fn credit_collections_total(&self) -> f64 {
        self.credit_collections.iter().map(|r|r.amount).sum()
    }
    pub fn cash_drawer_balance(&self) -> f64 {
        self.received_at_checkout+self.credit_collections_total()-self.expenses.iter().map(|r|r.amount).sum::<f64>()
    }
}
#[derive(Clone, Default, sqlx::FromRow)]
pub struct GroupRow {
    pub label: String,
    pub receipts: i64,
    pub quantity: f64,
    pub gross: f64,
    pub discount: f64,
    pub net: f64,
    pub cost: f64,
    pub savings: f64,
}
#[derive(Clone)]
pub struct LocationGroup {
    pub total: GroupRow,
    pub children: Vec<(GroupRow, usize)>,
}
#[derive(sqlx::FromRow)]
struct LocationReceipt { label: String, sale_id: i32 }

fn location_rollup(all: &[crate::locations::Location], rows: &[GroupRow], receipts: &[LocationReceipt]) -> Vec<LocationGroup> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut groups: BTreeMap<String,(LocationGroup,BTreeSet<i32>)> = BTreeMap::new();
    for row in rows {
        let location=all.iter().find(|l|l.name.trim().eq_ignore_ascii_case(row.label.trim()));
        let mut root=location;
        let mut seen=BTreeSet::new();
        let mut depth=0;
        while let Some(current)=root {
            if !seen.insert(current.id) { break; }
            let Some(parent)=current.parent_id.and_then(|id|all.iter().find(|l|l.id==id)) else {break};
            root=Some(parent);depth+=1;
        }
        let label=root.map(|l|l.name.clone()).unwrap_or_else(||row.label.clone());
        let (group,ids)=groups.entry(label.clone()).or_insert_with(||(LocationGroup{total:GroupRow{label,..Default::default()},children:Vec::new()},BTreeSet::new()));
        let total=&mut group.total;
        total.quantity+=row.quantity;total.gross+=row.gross;total.discount+=row.discount;
        total.net+=row.net;total.cost+=row.cost;total.savings+=row.savings;
        ids.extend(receipts.iter().filter(|r|r.label==row.label).map(|r|r.sale_id));
        let mut detail=row.clone();
        if let Some(location)=location {detail.label=crate::locations::display_path(all,location.id);}
        group.children.push((detail,depth));
    }
    let order=crate::locations::tree_order(all);
    let mut result=groups.into_values().map(|(mut group,ids)|{
        group.total.receipts=ids.len() as i64;
        group.children.sort_by_key(|(row,_)|order.iter().position(|(l,_)|crate::locations::display_path(all,l.id)==row.label).unwrap_or(usize::MAX));
        group
    }).collect::<Vec<_>>();
    result.sort_by(|a,b|b.total.net.total_cmp(&a.total.net).then(a.total.label.cmp(&b.total.label)));
    result
}

#[derive(Clone, sqlx::FromRow)]
pub struct ExpenseRow {
    pub label: String,
    pub records: i64,
    pub amount: f64,
}

const GROUP_LINES: &str = r#"
WITH RECURSIVE category_ancestry(category_id,ancestor_id) AS (
 SELECT id,id FROM categories
 UNION
 SELECT a.category_id,c.parent_id FROM category_ancestry a
 JOIN categories c ON c.id=a.ancestor_id WHERE c.parent_id IS NOT NULL
), category_roots AS (
 SELECT a.category_id,c.name FROM category_ancestry a
 JOIN categories c ON c.id=a.ancestor_id
 LEFT JOIN categories parent ON parent.id=c.parent_id WHERE parent.id IS NULL
), window_sales AS (
 SELECT * FROM sales WHERE status='completed' AND created_at >= $1 AND created_at < $2
), raw AS (
 SELECT s.id AS sale_id,si.id AS line_id,
 COALESCE(si.product_name,'[Receipt without items]') AS item,
 COALESCE(NULLIF(TRIM(si.location),''),'Legacy / unassigned') AS location,
 COALESCE(c.name,p.category,'Uncategorized') AS category,
 COALESCE(root.name,c.name,p.category,'Uncategorized') AS parent,
 COALESCE(si.qty,0)::numeric AS quantity,
 (COALESCE(si.qty,0)*COALESCE(si.price,0))::numeric AS gross,
 (COALESCE(si.qty,0)*COALESCE(si.cost,v.cost,p.cost,0))::numeric AS cost,
 COALESCE(s.discount_amount,0)::numeric AS header_discount,
 COALESCE(si.wholesale_savings,0)::numeric AS savings,
 COALESCE(si.wholesale_tier_min_qty,0) AS tier
 FROM window_sales s LEFT JOIN sale_items si ON si.sale_id=s.id
 LEFT JOIN products p ON p.id=COALESCE(si.product_id,(SELECT p2.id FROM products p2 WHERE p2.name=si.product_name ORDER BY p2.id DESC LIMIT 1))
 LEFT JOIN product_variants v ON v.id=si.variant_id AND v.product_id=p.id
 LEFT JOIN categories c ON c.id=COALESCE(p.category_id,(SELECT c2.id FROM categories c2 WHERE c2.name=p.category ORDER BY c2.id DESC LIMIT 1))
 LEFT JOIN category_roots root ON root.category_id=c.id
), portions AS (
 SELECT *,ROW_NUMBER() OVER(PARTITION BY sale_id ORDER BY line_id) AS pos,
 COUNT(*) OVER(PARTITION BY sale_id) AS line_count,
 ROUND(CASE WHEN SUM(gross) OVER(PARTITION BY sale_id)<>0
 THEN header_discount*gross/SUM(gross) OVER(PARTITION BY sale_id)
 ELSE header_discount/COUNT(*) OVER(PARTITION BY sale_id) END,2) AS portion
 FROM raw
), lines AS (
 SELECT *,CASE WHEN pos=line_count THEN header_discount-(SUM(portion) OVER(PARTITION BY sale_id)-portion) ELSE portion END AS discount
 FROM portions
) "#;
pub fn dates(from: &str, to: &str) -> Result<(NaiveDate, NaiveDate)> {
    let start = NaiveDate::parse_from_str(from, "%Y-%m-%d")?;
    let end = NaiveDate::parse_from_str(to, "%Y-%m-%d")?;
    ensure!(start <= end, "From date must not be after To date");
    Ok((
        start,
        end.succ_opt()
            .ok_or_else(|| anyhow::anyhow!("Invalid end date"))?,
    ))
}
pub(crate) async fn received_at_checkout(connection:&mut sqlx::PgConnection,start:NaiveDate,end:NaiveDate)->Result<f64>{
    Ok(sqlx::query_scalar("SELECT COALESCE(SUM(CASE WHEN COALESCE(payment,0)>COALESCE(change_amount,0) THEN COALESCE(payment,0)-COALESCE(change_amount,0) ELSE 0 END),0)::float8 FROM sales WHERE status='completed' AND created_at >= $1 AND created_at < $2")
        .bind(start.and_hms_opt(0,0,0).unwrap())
        .bind(end.and_hms_opt(0,0,0).unwrap())
        .fetch_one(connection).await?)
}

/// Collections are cash-flow records, not additional sales. Read the payment
/// ledger directly (no sale/invoice joins) and use repayment date, not sale date.
pub(crate) async fn credit_collections(connection:&mut sqlx::PgConnection,start:NaiveDate,end:NaiveDate)->Result<Vec<CreditCollectionRow>> {
    Ok(sqlx::query_as("SELECT COALESCE(NULLIF(trim(payment_method),''),'Other') AS label,COUNT(*) AS records,COALESCE(SUM(amount),0)::float8 AS amount FROM credit_payments WHERE left(payment_date,10)>=$1 AND left(payment_date,10)<$2 GROUP BY COALESCE(NULLIF(trim(payment_method),''),'Other') ORDER BY label")
        .bind(start.to_string()).bind(end.to_string()).fetch_all(connection).await?)
}

pub async fn load(pool: &PgPool, from: &str, to: &str) -> Result<Summary> {
    let (start, end) = dates(from, to)?;
    let locations=crate::locations::list_names(pool).await?;
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut result = Summary::default();
    result.received_at_checkout=received_at_checkout(&mut tx,start,end).await?;
    result.credit_collections=credit_collections(&mut tx,start,end).await?;
    for (field, daily) in [
        ("to_char(s.created_at,'YYYY-MM-DD')", true),
        ("COALESCE(NULLIF(s.payment_type,''),'Other')", false),
    ] {
        let sql=format!("WITH item_totals AS (SELECT si.sale_id,SUM(COALESCE(si.qty,0)*COALESCE(si.price,0)) AS gross,SUM(COALESCE(si.qty,0)*COALESCE(si.cost,pv.cost,p.cost,0)) AS cost,COUNT(*) FILTER(WHERE si.cost IS NULL) AS estimated FROM sale_items si JOIN sales s ON s.id=si.sale_id LEFT JOIN products p ON p.id=COALESCE(si.product_id,(SELECT p2.id FROM products p2 WHERE p2.name=si.product_name ORDER BY p2.id DESC LIMIT 1)) LEFT JOIN product_variants pv ON pv.id=si.variant_id AND pv.product_id=p.id WHERE s.created_at >= $1 AND s.created_at < $2 GROUP BY si.sale_id) SELECT {field} AS label,COUNT(*) FILTER(WHERE s.status='completed') AS receipts,COALESCE(SUM(s.total) FILTER(WHERE s.status='completed'),0)::float8 AS sales,COALESCE(SUM(i.gross) FILTER(WHERE s.status='completed'),0)::float8 AS gross,COALESCE(SUM(s.discount_amount) FILTER(WHERE s.status='completed'),0)::float8 AS discount,COALESCE(SUM(i.cost) FILTER(WHERE s.status='completed'),0)::float8 AS cost,COALESCE(SUM(s.total) FILTER(WHERE s.status='refunded'),0)::float8 AS refunds,COALESCE(SUM(i.estimated) FILTER(WHERE s.status='completed'),0)::bigint AS estimated FROM sales s LEFT JOIN item_totals i ON i.sale_id=s.id WHERE s.created_at >= $1 AND s.created_at < $2 AND s.status IN ('completed','refunded') GROUP BY {field} ORDER BY {field}");
        let rows = sqlx::query_as::<_, SummaryRow>(&sql)
            .bind(start.and_hms_opt(0, 0, 0).unwrap())
            .bind(end.and_hms_opt(0, 0, 0).unwrap())
            .fetch_all(&mut *tx)
            .await?;
        if daily {
            result.daily = rows;
        } else {
            result.payments = rows;
        }
    }
    for (field, filter) in [
        ("category", "TRUE"),
        ("parent", "TRUE"),
        ("item", "TRUE"),
        ("item", "savings>0 OR tier>0"),
        ("item", "header_discount>0"),
        ("location", "TRUE"),
    ] {
        let sql=format!("{GROUP_LINES} SELECT {field} AS label,COUNT(DISTINCT sale_id) AS receipts,SUM(quantity)::float8 AS quantity,SUM(gross)::float8 AS gross,SUM(discount)::float8 AS discount,SUM(gross-discount)::float8 AS net,SUM(cost)::float8 AS cost,SUM(savings)::float8 AS savings FROM lines WHERE {filter} GROUP BY {field} ORDER BY SUM(gross-discount) DESC,{field}");
        result.groups.push(
            sqlx::query_as(&sql)
                .bind(start.and_hms_opt(0, 0, 0).unwrap())
                .bind(end.and_hms_opt(0, 0, 0).unwrap())
                .fetch_all(&mut *tx)
                .await?,
        );
        result.group_receipts.push(
            sqlx::query_scalar(&format!(
                "{GROUP_LINES} SELECT COUNT(DISTINCT sale_id) FROM lines WHERE {filter}"
            ))
            .bind(start.and_hms_opt(0, 0, 0).unwrap())
            .bind(end.and_hms_opt(0, 0, 0).unwrap())
            .fetch_one(&mut *tx)
            .await?,
        );
    }
    let location_receipts:Vec<LocationReceipt>=sqlx::query_as(&format!("{GROUP_LINES} SELECT DISTINCT location AS label,sale_id FROM lines"))
        .bind(start.and_hms_opt(0,0,0).unwrap()).bind(end.and_hms_opt(0,0,0).unwrap()).fetch_all(&mut *tx).await?;
    result.location_groups=location_rollup(&locations,&result.groups[5],&location_receipts);
    result.expenses=sqlx::query_as("SELECT COALESCE(NULLIF(category,''),'Uncategorized') AS label,COUNT(*) AS records,COALESCE(SUM(amount),0)::float8 AS amount FROM expenses WHERE expense_date >= $1 AND expense_date < $2 GROUP BY COALESCE(NULLIF(category,''),'Uncategorized') ORDER BY SUM(amount) DESC,label").bind(start.to_string()).bind(end.to_string()).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parent_rollup_includes_nested_children_and_preserves_unknown_locations() {
        use crate::locations::Location;
        let all=vec![Location{id:1,name:"Parent".into(),parent_id:None},Location{id:2,name:"Room".into(),parent_id:Some(1)},Location{id:3,name:"Shelf".into(),parent_id:Some(2)}];
        let rows=vec![GroupRow{label:"Room".into(),net:10.0,quantity:1.0,..Default::default()},GroupRow{label:"Shelf".into(),net:20.0,quantity:2.0,..Default::default()},GroupRow{label:"Old location".into(),net:5.0,..Default::default()}];
        let receipts=vec![LocationReceipt{label:"Room".into(),sale_id:1},LocationReceipt{label:"Shelf".into(),sale_id:1},LocationReceipt{label:"Shelf".into(),sale_id:2},LocationReceipt{label:"Old location".into(),sale_id:1}];
        let groups=location_rollup(&all,&rows,&receipts);
        assert_eq!(groups.len(),2);
        assert_eq!(groups[0].total.label,"Parent");
        assert_eq!(groups[0].total.receipts,2);
        assert_eq!(groups[0].total.net,30.0);
        assert_eq!(groups[0].total.quantity,3.0);
        assert_eq!(groups[0].children[1].1,2);
        assert_eq!(groups[1].total.label,"Old location");
    }
    #[test]
    fn inclusive_range() {
        let (a, b) = dates("2026-09-17", "2026-09-17").unwrap();
        assert_eq!((b - a).num_days(), 1);
        assert!(dates("2026-09-18", "2026-09-17").is_err());
        assert!(dates("bad", "2026-09-17").is_err());
    }
    #[tokio::test]
    #[ignore="requires disposable PostgreSQL on port 55487"]
    async fn postgres_credit_collections_use_payment_dates_and_numeric_amounts()->Result<()> {
        let url=std::env::var("P1_TEST_DATABASE_URL")?;
        ensure!(url.contains("127.0.0.1:55487/"),"Only the isolated local test cluster is allowed");
        let pool:PgPool=::sqlx::postgres::PgPoolOptions::new().max_connections(1).connect(&url).await?.into();
        let mut connection=pool.acquire().await?;
        sqlx::query("CREATE TEMP TABLE credit_payments(payment_date text,payment_method text,amount numeric)").execute(&mut *connection).await?;
        sqlx::query("INSERT INTO credit_payments VALUES('2026-11-21','Cash',999),('2026-11-22','Cash',30000),('2026-11-22 23:59:59','Kpay',5000.25),('2026-11-23','Cash',888),('2026-11-22','',100),('2026-11-22',NULL,200)").execute(&mut *connection).await?;
        let (start,end)=dates("2026-11-22","2026-11-22")?;
        let rows=credit_collections(&mut connection,start,end).await?;
        assert_eq!(rows.len(),3);
        assert_eq!(rows.iter().map(|r|r.amount).sum::<f64>(),35300.25);
        assert_eq!(rows.iter().map(|r|r.records).sum::<i64>(),4);
        assert_eq!(rows.iter().find(|r|r.label=="Cash").unwrap().amount,30000.0);
        assert_eq!(rows.iter().find(|r|r.label=="Other").unwrap().amount,300.0);
        Ok(())
    }
}

#[derive(Clone, sqlx::FromRow)]
pub struct CategoryReceipt {
 pub id:i32,pub invoice:String,pub date:String,pub customer:String,pub total:f64,pub payment:String,
}
/// Match the exact category grouping used by the summary, including legacy names.
pub async fn category_receipts(pool:&PgPool,actor:&crate::auth::Session,category:&str,from:&str,to:&str,page:usize)->Result<Vec<CategoryReceipt>> {
 let (start,end)=dates(from,to)?;
 let offset=page.checked_mul(50).and_then(|n|i64::try_from(n).ok()).ok_or_else(||anyhow::anyhow!("Invalid page"))?;
 let mut tx=pool.begin().await?;
 sqlx::query("SET TRANSACTION READ ONLY").execute(&mut *tx).await?;
 sqlx::query("SET LOCAL statement_timeout='10s'").execute(&mut *tx).await?;
 actor.authorize(&mut tx,crate::auth::Permission::Manage).await?;
 let sql=format!("{GROUP_LINES} SELECT s.id,COALESCE(s.invoice_no,'Sale #'||s.id::text) AS invoice,s.created_at::text AS date,COALESCE(c.name,'Walk-in Customer') AS customer,s.total::float8 AS total,COALESCE(s.payment_type,'Cash') AS payment FROM window_sales s LEFT JOIN customers c ON c.id=s.customer_id WHERE EXISTS(SELECT 1 FROM lines l WHERE l.sale_id=s.id AND l.category=$3) ORDER BY s.created_at DESC,s.id DESC LIMIT 51 OFFSET $4");
 let rows=sqlx::query_as::<_,CategoryReceipt>(&sql).bind(start).bind(end).bind(category).bind(offset).fetch_all(&mut *tx).await?;
 tx.commit().await?;Ok(rows)
}
