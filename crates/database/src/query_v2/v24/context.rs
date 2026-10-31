use super::filter::{Bind, Predicate};
use super::page::statement;
use super::*;
use crate::fx_rate::v2::FxRateFactRowV2;
use crate::runtime::DatabaseRuntime;
use cyder_domain::request_evidence::v24::{FactIdV22, MoneyCurrencyV22};
use cyder_domain::{cost::accounting::AccountingMode, fx::v2::FxRateFactV2, model::BillingScene};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use diesel::{
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{HasSqlType, Untyped},
};
use diesel_async::AsyncConnection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalOwnerV24 {
    pub billing_profile_version_id: FactIdV22,
    pub model_id: FactIdV22,
    pub scene: BillingScene,
    pub accounting_mode: AccountingMode,
    pub rate_card_version_id: Option<FactIdV22>,
    pub currency: Option<MoneyCurrencyV22>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoricalRequestContextV24 {
    pub primary: Option<HistoricalOwnerV24>,
    pub tools: Vec<HistoricalToolContextV24>,
    pub fx: Vec<FxRateFactV2>,
}
#[derive(QueryableByName)]
pub(super) struct OwnerRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    model_id: i64,
    #[diesel(sql_type=Text)]
    billing_scene: String,
    #[diesel(sql_type=Text)]
    accounting_mode: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    bound_card_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    wanted_card_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    card_version_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    actual_card_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pricing_schema_version: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    currency_code: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    card_scene: Option<String>,
}
impl OwnerRow {
    fn decode(&self, model_id: Option<i64>) -> Result<HistoricalOwnerV24, PersistenceError> {
        if Some(self.model_id) != model_id
            || self.wanted_card_id != self.card_version_id
            || self.wanted_card_id.is_some()
                && (self.actual_card_id != self.bound_card_id
                    || self.pricing_schema_version != Some(5)
                    || self.card_scene.as_ref() != Some(&self.billing_scene)
                    || self.currency_code.is_none())
        {
            return Err(invalid(
                "missing or inconsistent historical pricing association",
            ));
        }
        let decode = |value: &str| serde_json::Value::String(value.to_owned());
        Ok(HistoricalOwnerV24 {
            billing_profile_version_id: FactIdV22::try_new(self.id)
                .map_err(|_| invalid("profile identity"))?,
            model_id: FactIdV22::try_new(self.model_id)
                .map_err(|_| invalid("profile Model identity"))?,
            scene: serde_json::from_value(decode(&self.billing_scene))
                .map_err(|_| invalid("profile scene"))?,
            accounting_mode: serde_json::from_value(decode(&self.accounting_mode))
                .map_err(|_| invalid("accounting mode"))?,
            rate_card_version_id: self
                .card_version_id
                .map(FactIdV22::try_new)
                .transpose()
                .map_err(|_| invalid("card identity"))?,
            currency: self
                .currency_code
                .as_ref()
                .map(|v| serde_json::from_value(decode(v)))
                .transpose()
                .map_err(|_| invalid("card currency"))?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalToolContextV24 {
    pub tool_ordinal: u32,
    pub owner: Option<HistoricalOwnerV24>,
}
pub(super) async fn load<C>(
    connection: &mut C,
    detail: &RequestDetailV24,
    database: &DatabaseRuntime,
    postgres: bool,
) -> Result<HistoricalRequestContextV24, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Nullable<BigInt>>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
    String: ToSql<Text, C::Backend>,
    OwnerRow: FromSqlRow<Untyped, C::Backend>,
    FxRateFactRowV2: FromSqlRow<Untyped, C::Backend>,
{
    let primary = (
        detail.billing.billing_profile_version_id,
        detail.billing.rate_card_version_id,
        detail.summary.record.model_id,
    );
    let tools = detail
        .tools
        .iter()
        .map(|t| {
            (
                t.billing.billing_profile_version_id,
                t.billing.rate_card_version_id,
                t.summary.model_id,
            )
        })
        .collect::<Vec<_>>();
    let mut wanted = std::collections::BTreeSet::new();
    for (profile, card, _) in std::iter::once(primary).chain(tools.iter().copied()) {
        if let Some(profile) = profile {
            wanted.insert((profile.get(), card.map(FactIdV22::get)));
        } else if card.is_some() {
            return Err(invalid("card reference has no billing profile"));
        }
    }
    let wanted = wanted.into_iter().collect::<Vec<_>>();
    let mut owners = std::collections::BTreeMap::new();
    for chunk in wanted.chunks(256) {
        let mut p = Predicate::default();
        let mut values = Vec::new();
        for (profile, card) in chunk {
            let profile = p.number(*profile);
            p.values.push(Bind::OptionalNumber(*card));
            let card = format!("\u{24}{}", p.values.len());
            values.push(format!("({profile},{card})"));
        }
        let sql = format!(
            "WITH wanted(profile_id,card_id) AS (VALUES {}) SELECT p.id,p.model_id,bp.billing_scene,p.accounting_mode,p.rate_card_id AS bound_card_id,w.card_id AS wanted_card_id,cv.id AS card_version_id,cv.rate_card_id AS actual_card_id,cv.pricing_schema_version,rc.currency_code,rc.billing_scene AS card_scene FROM wanted w JOIN model_billing_profile_version p ON p.id=w.profile_id JOIN model_billing_profile bp ON bp.id=p.profile_id LEFT JOIN rate_card_version cv ON cv.id=w.card_id LEFT JOIN rate_card rc ON rc.id=cv.rate_card_id",
            values.join(",")
        );
        crate::runtime::query_read::QueryReadScope::check_current(database)?;
        crate::runtime::query_read::before_statement(connection).await?;
        let rows = diesel_async::RunQueryDsl::load::<OwnerRow>(
            statement!(sql, p.values, postgres),
            &mut *connection,
        )
        .await?;
        if rows.len() != chunk.len() {
            return Err(invalid("missing historical billing profile"));
        }
        for row in rows {
            owners.insert((row.id, row.wanted_card_id), row);
        }
    }
    let owner=|(profile,card,model):(Option<FactIdV22>,Option<FactIdV22>,Option<i64>)|->Result<Option<HistoricalOwnerV24>,PersistenceError>{
        profile.map(|id|owners.get(&(id.get(),card.map(FactIdV22::get))).ok_or_else(||invalid("missing selected pricing history"))?.decode(model)).transpose()
    };
    let mut result = HistoricalRequestContextV24 {
        primary: owner(primary)?,
        tools: detail
            .tools
            .iter()
            .zip(tools)
            .map(|(tool, refs)| {
                Ok(HistoricalToolContextV24 {
                    tool_ordinal: tool.summary.tool_ordinal as u32,
                    owner: owner(refs)?,
                })
            })
            .collect::<Result<_, PersistenceError>>()?,
        fx: Vec::new(),
    };
    if !detail.billing.fx.is_empty() {
        crate::runtime::query_read::QueryReadScope::check_current(database)?;
        crate::runtime::query_read::before_statement(connection).await?;
        let mut p = Predicate::default();
        let ids = detail
            .billing
            .fx
            .iter()
            .map(|r| p.number(r.fx_rate_fact_id.get()))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at FROM fx_rate_fact WHERE id IN ({ids}) ORDER BY id"
        );
        let rows = diesel_async::RunQueryDsl::load::<FxRateFactRowV2>(
            statement!(sql, p.values, postgres),
            &mut *connection,
        )
        .await?;
        if rows.len() != detail.billing.fx.len() {
            return Err(invalid("missing referenced FX fact"));
        }
        for row in rows {
            let fact =
                FxRateFactV2::try_from(row).map_err(|_| invalid("invalid historical FX fact"))?;
            if !detail
                .billing
                .pricing_at
                .is_some_and(|at| fact.is_effective_at(at))
            {
                return Err(invalid("future referenced FX fact"));
            }
            result.fx.push(fact);
        }
    }
    Ok(result)
}
