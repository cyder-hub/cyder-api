use cyder_domain::channel::{ChannelCredentialForm, ChannelType};
use cyder_domain::enums::ProviderApiKeyMode;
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

            impl Into<$enum_ty> for Value {
                fn into(self) -> $enum_ty {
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
        OllamaCloud => "OLLAMA_CLOUD",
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
    provider_api_key_mode,
    ProviderApiKeyMode,
    ProviderApiKeyModeMapping,
    "provider_api_key_mode_enum",
    [Queue => "QUEUE", Random => "RANDOM"]
);

pub(crate) type DbChannelType = channel_type::Value;
pub(crate) type DbChannelCredentialForm = channel_credential_form::Value;
pub(crate) type DbProviderApiKeyMode = provider_api_key_mode::Value;

#[cfg(test)]
mod tests {
    use diesel::{Connection, QueryableByName, RunQueryDsl, SqliteConnection};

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
    fn every_stored_enum_has_an_explicit_bidirectional_database_mapping() {
        channel_type::assert_mapping_contract();
        channel_credential_form::assert_mapping_contract();
        provider_api_key_mode::assert_mapping_contract();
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
        let mut resource = crate::test_support::fresh::OwnedPostgres::new();
        crate::test_support::fresh::initialize_postgres(
            resource.connection(),
            crate::test_support::BootstrapFailure::None,
        )
        .unwrap();
        let mut connection = resource.connection();

        channel_type::assert_postgres_round_trip(&mut connection);
        channel_credential_form::assert_postgres_round_trip(&mut connection);
        provider_api_key_mode::assert_postgres_round_trip(&mut connection);
    }
}
