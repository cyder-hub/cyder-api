use super::*;
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{Bool, HasSqlType, Nullable, Untyped},
};
#[derive(QueryableByName)]
pub(super) struct Name {
    #[diesel(sql_type=Text)]
    kind: String,
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Nullable<Text>)]
    pub name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    pub provider_name: Option<String>,
    #[diesel(sql_type=Nullable<Bool>)]
    pub enabled: Option<bool>,
    #[diesel(sql_type=Bool)]
    pub deleted: bool,
}
pub(super) async fn load<C>(
    conn: &mut C,
    database: &DatabaseRuntime,
    groups: &[StatisticsGroupV24],
) -> Result<BTreeMap<StatisticsGroupV24, Name>, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Name: FromSqlRow<Untyped, C::Backend>,
{
    if groups.len() > 100 {
        return Err(invalid("model metadata page bound"));
    }
    let mut parts = Vec::new();
    for (kind, table, version, owner, label, join, provider_name) in [
        (
            "PROVIDER",
            "provider",
            "provider_version",
            "provider_id",
            "e.name",
            "",
            "CAST(NULL AS TEXT)",
        ),
        (
            "PHYSICAL",
            "model",
            "model_version",
            "model_id",
            "e.current_public_name",
            "LEFT JOIN provider p ON p.id=e.provider_id",
            "p.name",
        ),
        (
            "LOGICAL",
            "logical_model",
            "logical_model_version",
            "logical_model_id",
            "e.current_public_name",
            "",
            "CAST(NULL AS TEXT)",
        ),
    ] {
        let ids = groups
            .iter()
            .filter_map(|group| match (kind, *group) {
                ("PROVIDER", StatisticsGroupV24::Provider(id))
                | ("PHYSICAL", StatisticsGroupV24::Physical(id))
                | ("LOGICAL", StatisticsGroupV24::Logical(id)) => Some(id),
                _ => None,
            })
            .collect::<Vec<_>>();
        if ids.is_empty() {
            continue;
        }
        if ids.iter().any(|id| *id <= 0) {
            return Err(invalid("model metadata identity"));
        }
        let ids = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        parts.push(format!("SELECT CAST('{kind}' AS TEXT) AS kind,CAST(e.id AS BIGINT) AS id,{label} AS name,{provider_name} AS provider_name,v.is_enabled AS enabled,(e.deleted_at IS NOT NULL) AS deleted FROM {table} e LEFT JOIN {version} v ON v.id=e.current_version_id AND v.{owner}=e.id {join} WHERE e.id IN ({ids})"));
    }
    if parts.is_empty() {
        return Ok(BTreeMap::new());
    }
    QueryReadScope::check_current(database)?;
    crate::runtime::query_read::before_statement(conn).await?;
    let sql = parts.join(" UNION ALL ");
    let rows = diesel_async::RunQueryDsl::load::<Name>(diesel::sql_query(sql), conn).await?;
    let mut names = BTreeMap::new();
    for row in rows {
        let group = ranking::group_v24(&row.kind, row.id)?;
        if names.insert(group, row).is_some() {
            return Err(integrity("duplicate model metadata"));
        }
    }
    let expected = groups
        .iter()
        .filter(|g| {
            !matches!(
                g,
                StatisticsGroupV24::Unknown | StatisticsGroupV24::PhysicalDirect
            )
        })
        .count();
    if names.len() != expected {
        return Err(integrity("missing retained model metadata"));
    }
    Ok(names)
}
