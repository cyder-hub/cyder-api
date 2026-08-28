use diesel::prelude::*;

use {
    crate::db_object_no_default,
    cyder_domain::enums::{FxObservationKind, FxRateDerivation, FxRateProvider},
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = fx_rate_source_state)]
    pub struct FxRateSourceStateRow {
        pub(crate) id: i16,
        pub(crate) automatic_enabled: bool,
        #[diesel(deserialize_as = crate::schema::db_enum::DbFxRateProvider)]
        #[diesel(serialize_as = crate::schema::db_enum::DbFxRateProvider)]
        pub(crate) active_provider: FxRateProvider,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableFxRateProvider)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableFxRateProvider)]
        pub(crate) pending_provider: Option<FxRateProvider>,
        pub(crate) manual_override: bool,
        pub(crate) revision: i64,
        pub(crate) last_attempt_at: Option<i64>,
        pub(crate) last_success_at: Option<i64>,
        pub(crate) last_error_code: Option<String>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = fx_rate_observation)]
    pub struct FxRateObservationRow {
        pub(crate) id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbFxObservationKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbFxObservationKind)]
        pub(crate) kind: FxObservationKind,
        #[diesel(deserialize_as = crate::schema::db_enum::DbFxRateProvider)]
        #[diesel(serialize_as = crate::schema::db_enum::DbFxRateProvider)]
        pub(crate) provider: FxRateProvider,
        pub(crate) provider_date: String,
        pub(crate) published_at: i64,
        pub(crate) fetched_at: i64,
        pub(crate) effective_at: i64,
        pub(crate) server_local_date: String,
        pub(crate) fingerprint: String,
        pub(crate) raw_sha256: Option<String>,
        pub(crate) manual_reason: Option<String>,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = fx_rate_fact)]
    pub struct FxRateFactRow {
        pub(crate) id: i64,
        pub(crate) observation_id: i64,
        pub(crate) base_currency: String,
        pub(crate) quote_currency: String,
        pub(crate) rate_numerator: i64,
        pub(crate) rate_denominator: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbFxRateDerivation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbFxRateDerivation)]
        pub(crate) derivation: FxRateDerivation,
        pub(crate) parent_fact_id_a: Option<i64>,
        pub(crate) parent_fact_id_b: Option<i64>,
        pub(crate) provider_date: String,
        pub(crate) published_at: i64,
        pub(crate) effective_at: i64,
        pub(crate) fingerprint: String,
        pub(crate) created_at: i64,
    }
}
