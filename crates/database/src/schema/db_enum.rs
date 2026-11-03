use cyder_domain::api_key::ApiKeyQuotaWindowKind;
use cyder_domain::channel::{ChannelCredentialForm, ChannelType};
use cyder_domain::enums::*;
use diesel::{
    Queryable,
    backend::Backend,
    deserialize::{self, FromSql},
    expression::AsExpression,
    internal::derives::as_expression::Bound,
    pg::{Pg, PgValue},
    query_builder::QueryId,
    serialize::{self, IsNull, Output, ToSql},
    sql_types::{Nullable, SingleValue, SqlType, Text, is_nullable::NotNull},
    sqlite::Sqlite,
};
use std::{fmt, io::Write, marker::PhantomData};

pub trait EnumMapping: SqlType<IsNull = NotNull> + SingleValue {
    type Domain: Clone + fmt::Debug;

    fn as_db_str(value: &Self::Domain) -> &'static str;
    fn parse(bytes: &[u8]) -> deserialize::Result<Self::Domain>;
}

#[derive(Clone)]
pub struct DbEnumValue<T, M> {
    value: T,
    _mapping: PhantomData<M>,
}

#[derive(Clone)]
pub struct NullableDbEnumValue<T, M> {
    value: Option<T>,
    _mapping: PhantomData<M>,
}

impl<T, M> NullableDbEnumValue<T, M> {
    fn into_domain(self) -> Option<T> {
        self.value
    }
}

impl<T, M> From<Option<T>> for NullableDbEnumValue<T, M> {
    fn from(value: Option<T>) -> Self {
        Self {
            value,
            _mapping: PhantomData,
        }
    }
}

impl<T: Clone, M> From<&Option<T>> for NullableDbEnumValue<T, M> {
    fn from(value: &Option<T>) -> Self {
        Self::from(value.clone())
    }
}

impl<T: fmt::Debug, M> fmt::Debug for NullableDbEnumValue<T, M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("NullableDbEnumValue")
            .field(&self.value)
            .finish()
    }
}

impl<T, M> DbEnumValue<T, M> {
    fn into_domain(self) -> T {
        self.value
    }
}

impl<T, M> From<T> for DbEnumValue<T, M> {
    fn from(value: T) -> Self {
        Self {
            value,
            _mapping: PhantomData,
        }
    }
}

impl<T: Clone, M> From<&T> for DbEnumValue<T, M> {
    fn from(value: &T) -> Self {
        Self::from(value.clone())
    }
}

impl<T: fmt::Debug, M> fmt::Debug for DbEnumValue<T, M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("DbEnumValue")
            .field(&self.value)
            .finish()
    }
}

impl<T, M> AsExpression<Text> for DbEnumValue<T, M> {
    type Expression = Bound<Text, Self>;

    fn as_expression(self) -> Self::Expression {
        Bound::new(self)
    }
}

impl<T, M> AsExpression<Nullable<Text>> for DbEnumValue<T, M> {
    type Expression = Bound<Nullable<Text>, Self>;

    fn as_expression(self) -> Self::Expression {
        Bound::new(self)
    }
}

impl<T, M> AsExpression<Nullable<Text>> for NullableDbEnumValue<T, M> {
    type Expression = Bound<Nullable<Text>, Self>;

    fn as_expression(self) -> Self::Expression {
        Bound::new(self)
    }
}

impl<T, M, DB> ToSql<Nullable<Text>, DB> for DbEnumValue<T, M>
where
    DB: Backend,
    Self: ToSql<Text, DB>,
{
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, DB>) -> serialize::Result {
        ToSql::<Text, DB>::to_sql(self, out)
    }
}

impl<M> FromSql<Text, Pg> for DbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    fn from_sql(raw: PgValue<'_>) -> deserialize::Result<Self> {
        Ok(Self::from(M::parse(raw.as_bytes())?))
    }
}

impl<M> ToSql<Text, Pg> for DbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        out.write_all(M::as_db_str(&self.value).as_bytes())?;
        Ok(IsNull::No)
    }
}

impl<M> Queryable<Text, Pg> for DbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    type Row = Self;

    fn build(row: Self::Row) -> deserialize::Result<Self> {
        Ok(row)
    }
}

impl<M> FromSql<Text, Sqlite> for DbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    fn from_sql(value: <Sqlite as Backend>::RawValue<'_>) -> deserialize::Result<Self> {
        let value = <String as FromSql<Text, Sqlite>>::from_sql(value)?;
        Ok(Self::from(M::parse(value.as_bytes())?))
    }
}

impl<M> ToSql<Text, Sqlite> for DbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        <str as ToSql<diesel::sql_types::Text, Sqlite>>::to_sql(M::as_db_str(&self.value), out)
    }
}

impl<M> Queryable<Text, Sqlite> for DbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    type Row = Self;

    fn build(row: Self::Row) -> deserialize::Result<Self> {
        Ok(row)
    }
}

impl<M> ToSql<Nullable<Text>, Pg> for NullableDbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
        match &self.value {
            Some(value) => {
                out.write_all(M::as_db_str(value).as_bytes())?;
                Ok(IsNull::No)
            }
            None => Ok(IsNull::Yes),
        }
    }
}

impl<M> Queryable<Nullable<Text>, Pg> for NullableDbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    type Row = Option<DbEnumValue<M::Domain, M>>;

    fn build(row: Self::Row) -> deserialize::Result<Self> {
        Ok(Self::from(row.map(DbEnumValue::into_domain)))
    }
}

impl<M> ToSql<Nullable<Text>, Sqlite> for NullableDbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Sqlite>) -> serialize::Result {
        match &self.value {
            Some(value) => {
                <str as ToSql<diesel::sql_types::Text, Sqlite>>::to_sql(M::as_db_str(value), out)
            }
            None => Ok(IsNull::Yes),
        }
    }
}

impl<M> Queryable<Nullable<Text>, Sqlite> for NullableDbEnumValue<M::Domain, M>
where
    M: EnumMapping,
{
    type Row = Option<DbEnumValue<M::Domain, M>>;

    fn build(row: Self::Row) -> deserialize::Result<Self> {
        Ok(Self::from(row.map(DbEnumValue::into_domain)))
    }
}

macro_rules! db_enum_mapping {
    (
        $module:ident,
        $enum_ty:ident,
        $mapping:ident,
        $pg_type:literal,
        [$($variant:ident => $db_value:literal),+ $(,)?]
    ) => {
        mod $module {
            use super::*;

            #[derive(Clone, SqlType, QueryId)]
            #[diesel(sqlite_type(name = "Text"))]
            #[diesel(postgres_type(name = $pg_type))]
            pub struct $mapping;

            impl EnumMapping for $mapping {
                type Domain = $enum_ty;

                fn as_db_str(value: &Self::Domain) -> &'static str {
                    match value {
                        $($enum_ty::$variant => $db_value),+
                    }
                }

                fn parse(bytes: &[u8]) -> deserialize::Result<Self::Domain> {
                    $(if bytes == $db_value.as_bytes() {
                        return Ok($enum_ty::$variant);
                    })+
                    Err(format!(
                        "Unrecognized enum variant: '{}'",
                        String::from_utf8_lossy(bytes)
                    )
                    .into())
                }
            }

            pub(crate) type Value = DbEnumValue<$enum_ty, $mapping>;
            pub(crate) type NullableValue = NullableDbEnumValue<$enum_ty, $mapping>;

            impl Into<$enum_ty> for Value {
                fn into(self) -> $enum_ty {
                    self.into_domain()
                }
            }

            impl Into<Option<$enum_ty>> for NullableValue {
                fn into(self) -> Option<$enum_ty> {
                    self.into_domain()
                }
            }

            #[cfg(test)]
            pub(super) fn assert_mapping_contract() {
                for (domain, database) in [$(($enum_ty::$variant, $db_value)),+] {
                    assert_eq!($mapping::as_db_str(&domain), database);
                    assert_eq!(
                        $mapping::parse(database.as_bytes())
                            .expect("known database enum should parse"),
                        domain
                    );
                }
                assert!($mapping::parse(b"__UNKNOWN_DATABASE_ENUM__").is_err());
            }

            #[cfg(test)]
            pub(super) fn assert_postgres_round_trip(connection: &mut diesel::PgConnection) {
                use diesel::RunQueryDsl;

                #[derive(Debug, diesel::QueryableByName)]
                struct RoundTripRow {
                    #[diesel(sql_type = diesel::sql_types::Text)]
                    #[diesel(deserialize_as = Value)]
                    value: $enum_ty,
                }

                for domain in [$($enum_ty::$variant),+] {
                    let row = diesel::sql_query("SELECT $1 AS value")
                        .bind::<diesel::sql_types::Text, _>(Value::from(domain.clone()))
                        .get_result::<RoundTripRow>(connection)
                        .expect("known enum should round trip through PostgreSQL");
                    assert_eq!(row.value, domain);
                }
                let error = diesel::sql_query(
                    "SELECT '__UNKNOWN_DATABASE_ENUM__'::text AS value"
                )
                .get_result::<RoundTripRow>(connection)
                .expect_err("unknown PostgreSQL enum value must fail");
                assert!(error.to_string().contains("Unrecognized enum variant"));
            }
        }

        #[allow(unused_imports)]
        pub(crate) use $module::$mapping;
    };
}

db_enum_mapping!(
    channel_type,
    ChannelType,
    ChannelTypeMapping,
    "channel_type_enum",
    [
        Openai => "OPENAI",
        Anthropic => "ANTHROPIC",
        Gemini => "GEMINI",
        VertexAi => "VERTEX_AI",
        OpenaiCompatible => "OPENAI_COMPATIBLE",
        ResponsesCompatible => "RESPONSES_COMPATIBLE",
        AnthropicCompatible => "ANTHROPIC_COMPATIBLE",
        GeminiCompatible => "GEMINI_COMPATIBLE",
        Deepseek => "DEEPSEEK",
        Clinepass => "CLINEPASS",
        Cliproxyapi => "CLIPROXYAPI",
        Siliconflow => "SILICONFLOW",
        Openrouter => "OPENROUTER",
        OpencodeZen => "OPENCODE_ZEN",
        Xai => "XAI",
        NewApi => "NEW_API",
        OpencodeGo => "OPENCODE_GO",
        CommandCode => "COMMAND_CODE",
    ]
);
db_enum_mapping!(
    channel_credential_form,
    ChannelCredentialForm,
    ChannelCredentialFormMapping,
    "channel_credential_form_enum",
    [ApiKey => "API_KEY", VertexServiceAccount => "VERTEX_SERVICE_ACCOUNT"]
);
db_enum_mapping!(
    downstream_protocol,
    DownstreamProtocol,
    DownstreamProtocolMapping,
    "downstream_protocol_enum",
    [
        Openai => "OPENAI",
        Responses => "RESPONSES",
        Anthropic => "ANTHROPIC",
        Gemini => "GEMINI",
    ]
);
db_enum_mapping!(
    upstream_protocol,
    UpstreamProtocol,
    UpstreamProtocolMapping,
    "upstream_protocol_enum",
    [
        Openai => "OPENAI",
        Responses => "RESPONSES",
        Anthropic => "ANTHROPIC",
        Gemini => "GEMINI",
    ]
);
db_enum_mapping!(
    upstream_outcome,
    UpstreamOutcome,
    UpstreamOutcomeMapping,
    "upstream_outcome_enum",
    [
        NotDispatched => "NOT_DISPATCHED",
        Succeeded => "SUCCEEDED",
        Failed => "FAILED",
        Indeterminate => "INDETERMINATE",
    ]
);
db_enum_mapping!(
    request_operation,
    RequestOperation,
    RequestOperationMapping,
    "request_operation_enum",
    [
        Conversation => "CONVERSATION",
        ImageGeneration => "IMAGE_GENERATION",
        ImageEdit => "IMAGE_EDIT",
        Embedding => "EMBEDDING",
        Rerank => "RERANK",
        CountTokens => "COUNT_TOKENS",
    ]
);
db_enum_mapping!(
    request_record_status,
    RequestRecordStatus,
    RequestRecordStatusMapping,
    "request_record_status_enum",
    [Success => "SUCCESS", Error => "ERROR", Cancelled => "CANCELLED"]
);
db_enum_mapping!(
    request_stream_mode,
    RequestStreamMode,
    RequestStreamModeMapping,
    "request_stream_mode_enum",
    [
        Streaming => "STREAMING",
        NonStreaming => "NON_STREAMING",
        Unknown => "UNKNOWN",
    ]
);
db_enum_mapping!(
    actual_response_mode,
    ActualResponseMode,
    ActualResponseModeMapping,
    "actual_response_mode_enum",
    [
        NotFormed => "NOT_FORMED",
        NonStreaming => "NON_STREAMING",
        Streaming => "STREAMING",
    ]
);
db_enum_mapping!(
    execution_stage,
    ExecutionStage,
    ExecutionStageMapping,
    "execution_stage_enum",
    [
        Receive => "receive",
        Authentication => "authentication",
        Parse => "parse",
        Capability => "capability",
        Patch => "patch",
        Transform => "transform",
        Materialize => "materialize",
        Governance => "governance",
        Connect => "connect",
        UpstreamResponse => "upstream_response",
        DownstreamSend => "downstream_send",
    ]
);
db_enum_mapping!(timeout_phase, TimeoutPhase, TimeoutPhaseMapping, "timeout_phase_enum", [
    Connect => "connect",
    RequestSend => "request_send",
    FirstByte => "first_byte",
    ResponseIdle => "response_idle",
    Total => "total",
]);
db_enum_mapping!(
    response_visibility,
    ResponseVisibility,
    ResponseVisibilityMapping,
    "response_visibility_enum",
    [
        NotVisible => "not_visible",
        HeadersCommitted => "headers_committed",
        BodyStarted => "body_started",
        Unknown => "unknown",
    ]
);
db_enum_mapping!(
    provider_api_key_mode,
    ProviderApiKeyMode,
    ProviderApiKeyModeMapping,
    "provider_api_key_mode_enum",
    [Queue => "QUEUE", Random => "RANDOM"]
);
db_enum_mapping!(action, Action, ActionMapping, "action_enum", [
    Deny => "DENY",
    Allow => "ALLOW",
]);
db_enum_mapping!(
    api_key_quota_window_kind,
    ApiKeyQuotaWindowKind,
    ApiKeyQuotaWindowKindMapping,
    "api_key_quota_window_kind_enum",
    [Day => "DAY", Month => "MONTH"]
);
db_enum_mapping!(rule_scope, RuleScope, RuleScopeMapping, "rule_scope_enum", [
    Provider => "PROVIDER",
    Model => "MODEL",
    LogicalModel => "LOGICAL_MODEL",
]);
db_enum_mapping!(
    request_patch_placement,
    RequestPatchPlacement,
    RequestPatchPlacementMapping,
    "request_patch_placement_enum",
    [Header => "HEADER", Query => "QUERY", Body => "BODY"]
);
db_enum_mapping!(
    request_patch_operation,
    RequestPatchOperation,
    RequestPatchOperationMapping,
    "request_patch_operation_enum",
    [Set => "SET", Remove => "REMOVE"]
);
db_enum_mapping!(billing_mode, BillingMode, BillingModeMapping, "billing_mode_enum", [
    Free => "FREE",
    Metered => "METERED",
]);
db_enum_mapping!(
    account_currency,
    AccountCurrency,
    AccountCurrencyMapping,
    "account_currency_enum",
    [Cny => "CNY", Usd => "USD"]
);
db_enum_mapping!(
    cost_non_billable_reason,
    CostNonBillableReason,
    CostNonBillableReasonMapping,
    "cost_non_billable_reason_enum",
    [ModelFree => "MODEL_FREE", CountTokens => "COUNT_TOKENS"]
);
db_enum_mapping!(
    credit_account_status,
    CreditAccountStatus,
    CreditAccountStatusMapping,
    "credit_account_status_enum",
    [Open => "OPEN", Closed => "CLOSED"]
);
db_enum_mapping!(
    credit_transaction_kind,
    CreditTransactionKind,
    CreditTransactionKindMapping,
    "credit_transaction_kind_enum",
    [
        OpeningGrant => "OPENING_GRANT",
        PeriodicGrant => "PERIODIC_GRANT",
        ManualAdd => "MANUAL_ADD",
        ManualDeduct => "MANUAL_DEDUCT",
        ManualSet => "MANUAL_SET",
        CostDebit => "COST_DEBIT",
    ]
);
db_enum_mapping!(
    credit_settlement_status,
    CreditSettlementStatus,
    CreditSettlementStatusMapping,
    "credit_settlement_status_enum",
    [
        Settled => "SETTLED",
        PartiallySettled => "PARTIALLY_SETTLED",
        Unsettled => "UNSETTLED",
    ]
);
db_enum_mapping!(
    credit_replenishment_mode,
    CreditReplenishmentMode,
    CreditReplenishmentModeMapping,
    "credit_replenishment_mode_enum",
    [FixedGrant => "FIXED_GRANT", TopUpTo => "TOP_UP_TO"]
);
db_enum_mapping!(
    credit_replenishment_interval,
    CreditReplenishmentInterval,
    CreditReplenishmentIntervalMapping,
    "credit_replenishment_interval_enum",
    [Daily => "DAILY", Weekly => "WEEKLY", Monthly => "MONTHLY"]
);
db_enum_mapping!(
    fx_observation_kind,
    FxObservationKind,
    FxObservationKindMapping,
    "fx_observation_kind_enum",
    [Automatic => "AUTOMATIC", Manual => "MANUAL"]
);
db_enum_mapping!(
    fx_rate_provider,
    FxRateProvider,
    FxRateProviderMapping,
    "fx_rate_provider_enum",
    [Ecb => "ECB"]
);
db_enum_mapping!(
    fx_rate_derivation,
    FxRateDerivation,
    FxRateDerivationMapping,
    "fx_rate_derivation_enum",
    [Direct => "DIRECT", Inverse => "INVERSE", Cross => "CROSS"]
);

pub(crate) type DbChannelType = channel_type::Value;
pub(crate) type DbChannelCredentialForm = channel_credential_form::Value;
pub(crate) type DbDownstreamProtocol = downstream_protocol::Value;
pub(crate) type DbUpstreamProtocol = upstream_protocol::Value;
pub(crate) type DbNullableUpstreamProtocol = upstream_protocol::NullableValue;
pub(crate) type DbUpstreamOutcome = upstream_outcome::Value;
pub(crate) type DbRequestOperation = request_operation::Value;
pub(crate) type DbRequestRecordStatus = request_record_status::Value;
pub(crate) type DbRequestStreamMode = request_stream_mode::Value;
pub(crate) type DbActualResponseMode = actual_response_mode::Value;
pub(crate) type DbExecutionStage = execution_stage::Value;
pub(crate) type DbNullableTimeoutPhase = timeout_phase::NullableValue;
pub(crate) type DbResponseVisibility = response_visibility::Value;
pub(crate) type DbProviderApiKeyMode = provider_api_key_mode::Value;
pub(crate) type DbAction = action::Value;
pub(crate) type DbApiKeyQuotaWindowKind = api_key_quota_window_kind::Value;
pub(crate) type DbRuleScope = rule_scope::Value;
pub(crate) type DbBillingMode = billing_mode::Value;
pub(crate) type DbAccountCurrency = account_currency::Value;
pub(crate) type DbNullableCostNonBillableReason = cost_non_billable_reason::NullableValue;
pub(crate) type DbCreditAccountStatus = credit_account_status::Value;
pub(crate) type DbCreditTransactionKind = credit_transaction_kind::Value;
pub(crate) type DbCreditSettlementStatus = credit_settlement_status::Value;
pub(crate) type DbCreditReplenishmentMode = credit_replenishment_mode::Value;
pub(crate) type DbCreditReplenishmentInterval = credit_replenishment_interval::Value;
pub(crate) type DbFxObservationKind = fx_observation_kind::Value;
pub(crate) type DbNullableFxRateProvider = fx_rate_provider::NullableValue;
pub(crate) type DbFxRateDerivation = fx_rate_derivation::Value;

#[cfg(test)]
mod tests {
    use diesel::{Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection};

    use super::*;

    #[derive(Debug, QueryableByName)]
    struct ChannelTypeRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        #[diesel(deserialize_as = DbChannelType)]
        value: ChannelType,
    }

    #[derive(Debug, QueryableByName)]
    struct CredentialFormRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        #[diesel(deserialize_as = DbChannelCredentialForm)]
        value: ChannelCredentialForm,
    }

    #[test]
    fn every_domain_enum_has_an_explicit_bidirectional_database_mapping() {
        channel_type::assert_mapping_contract();
        channel_credential_form::assert_mapping_contract();
        downstream_protocol::assert_mapping_contract();
        upstream_protocol::assert_mapping_contract();
        upstream_outcome::assert_mapping_contract();
        request_operation::assert_mapping_contract();
        request_record_status::assert_mapping_contract();
        request_stream_mode::assert_mapping_contract();
        actual_response_mode::assert_mapping_contract();
        execution_stage::assert_mapping_contract();
        timeout_phase::assert_mapping_contract();
        response_visibility::assert_mapping_contract();
        provider_api_key_mode::assert_mapping_contract();
        action::assert_mapping_contract();
        api_key_quota_window_kind::assert_mapping_contract();
        rule_scope::assert_mapping_contract();
        request_patch_placement::assert_mapping_contract();
        request_patch_operation::assert_mapping_contract();
        billing_mode::assert_mapping_contract();
        account_currency::assert_mapping_contract();
        cost_non_billable_reason::assert_mapping_contract();
        credit_account_status::assert_mapping_contract();
        credit_transaction_kind::assert_mapping_contract();
        credit_settlement_status::assert_mapping_contract();
        credit_replenishment_mode::assert_mapping_contract();
        credit_replenishment_interval::assert_mapping_contract();
        fx_observation_kind::assert_mapping_contract();
        fx_rate_provider::assert_mapping_contract();
        fx_rate_derivation::assert_mapping_contract();
    }

    #[test]
    fn sqlite_round_trip_uses_domain_enum_and_rejects_unknown_value() {
        let mut connection =
            SqliteConnection::establish(":memory:").expect("in-memory SQLite should establish");
        for channel in [
            ChannelType::Openai,
            ChannelType::Anthropic,
            ChannelType::Gemini,
            ChannelType::VertexAi,
            ChannelType::OpenaiCompatible,
            ChannelType::ResponsesCompatible,
            ChannelType::AnthropicCompatible,
            ChannelType::GeminiCompatible,
            ChannelType::Deepseek,
            ChannelType::Clinepass,
        ] {
            let row = diesel::sql_query("SELECT ? AS value")
                .bind::<diesel::sql_types::Text, _>(DbChannelType::from(channel))
                .get_result::<ChannelTypeRow>(&mut connection)
                .expect("known channel should round trip through SQLite");
            assert_eq!(row.value, channel);
        }

        let error = diesel::sql_query("SELECT '__UNKNOWN_DATABASE_ENUM__' AS value")
            .get_result::<ChannelTypeRow>(&mut connection)
            .expect_err("unknown database enum must fail");
        assert!(error.to_string().contains("Unrecognized enum variant"));

        for retired in ["GEMINI_OPENAI", "VERTEX", "RESPONSES"] {
            assert!(
                diesel::sql_query("SELECT ? AS value")
                    .bind::<diesel::sql_types::Text, _>(retired)
                    .get_result::<ChannelTypeRow>(&mut connection)
                    .is_err()
            );
        }
    }

    #[test]
    fn sqlite_credential_forms_round_trip_without_legacy_profile_coercion() {
        let mut connection = SqliteConnection::establish(":memory:").unwrap();
        for form in [
            ChannelCredentialForm::ApiKey,
            ChannelCredentialForm::VertexServiceAccount,
        ] {
            let row = diesel::sql_query("SELECT ? AS value")
                .bind::<diesel::sql_types::Text, _>(DbChannelCredentialForm::from(form))
                .get_result::<CredentialFormRow>(&mut connection)
                .unwrap();
            assert_eq!(row.value, form);
        }
        for unknown in ["NONE", "OPENROUTER_USAGE_COST_USD", "VERTEX", ""] {
            assert!(
                diesel::sql_query("SELECT ? AS value")
                    .bind::<diesel::sql_types::Text, _>(unknown)
                    .get_result::<CredentialFormRow>(&mut connection)
                    .is_err()
            );
        }
    }

    #[test]
    #[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
    fn postgres_round_trip_covers_every_database_enum_mapping() {
        const URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
        const DATABASE_NAME: &str = "cyder_schema_test";
        let database_url = std::env::var(URL_ENV)
            .unwrap_or_else(|_| panic!("{URL_ENV} must point to the dedicated enum test database"));
        crate::TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            DATABASE_NAME,
            "postgres",
        );
        let mut connection = PgConnection::establish(&database_url)
            .expect("PostgreSQL enum test connection should establish");
        crate::run_postgres_migrations(&mut connection)
            .expect("PostgreSQL enum test migrations should run");

        channel_type::assert_postgres_round_trip(&mut connection);
        channel_credential_form::assert_postgres_round_trip(&mut connection);
        downstream_protocol::assert_postgres_round_trip(&mut connection);
        upstream_protocol::assert_postgres_round_trip(&mut connection);
        upstream_outcome::assert_postgres_round_trip(&mut connection);
        request_operation::assert_postgres_round_trip(&mut connection);
        request_record_status::assert_postgres_round_trip(&mut connection);
        request_stream_mode::assert_postgres_round_trip(&mut connection);
        actual_response_mode::assert_postgres_round_trip(&mut connection);
        execution_stage::assert_postgres_round_trip(&mut connection);
        timeout_phase::assert_postgres_round_trip(&mut connection);
        response_visibility::assert_postgres_round_trip(&mut connection);
        provider_api_key_mode::assert_postgres_round_trip(&mut connection);
        action::assert_postgres_round_trip(&mut connection);
        api_key_quota_window_kind::assert_postgres_round_trip(&mut connection);
        rule_scope::assert_postgres_round_trip(&mut connection);
        request_patch_placement::assert_postgres_round_trip(&mut connection);
        request_patch_operation::assert_postgres_round_trip(&mut connection);
        billing_mode::assert_postgres_round_trip(&mut connection);
        account_currency::assert_postgres_round_trip(&mut connection);
        cost_non_billable_reason::assert_postgres_round_trip(&mut connection);
        credit_account_status::assert_postgres_round_trip(&mut connection);
        credit_transaction_kind::assert_postgres_round_trip(&mut connection);
        credit_settlement_status::assert_postgres_round_trip(&mut connection);
        credit_replenishment_mode::assert_postgres_round_trip(&mut connection);
        credit_replenishment_interval::assert_postgres_round_trip(&mut connection);
        fx_observation_kind::assert_postgres_round_trip(&mut connection);
        fx_rate_provider::assert_postgres_round_trip(&mut connection);
        fx_rate_derivation::assert_postgres_round_trip(&mut connection);
    }
}
