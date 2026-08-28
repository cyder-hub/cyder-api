use diesel::prelude::*;

use {
    crate::db_object_no_default,
    cyder_domain::enums::{
        AccountCurrency, CreditAccountStatus, CreditReplenishmentInterval, CreditReplenishmentMode,
        CreditSettlementStatus, CreditTransactionKind,
    },
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = credit_account)]
    pub struct CreditAccountRow {
        pub(crate) id: i64,
        pub(crate) api_key_id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbAccountCurrency)]
        #[diesel(serialize_as = crate::schema::db_enum::DbAccountCurrency)]
        pub(crate) currency: AccountCurrency,
        #[diesel(deserialize_as = crate::schema::db_enum::DbCreditAccountStatus)]
        #[diesel(serialize_as = crate::schema::db_enum::DbCreditAccountStatus)]
        pub(crate) status: CreditAccountStatus,
        pub(crate) revision: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
        pub(crate) closed_at: Option<i64>,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = credit_transaction)]
    pub struct CreditTransactionRow {
        pub(crate) id: i64,
        pub(crate) credit_account_id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbCreditTransactionKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbCreditTransactionKind)]
        pub(crate) kind: CreditTransactionKind,
        pub(crate) amount_picos: i64,
        pub(crate) operation_id: Option<String>,
        pub(crate) reason: Option<String>,
        pub(crate) request_record_id: Option<i64>,
        pub(crate) replenishment_cycle_id: Option<i64>,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = credit_balance_projection)]
    #[diesel(primary_key(credit_account_id))]
    pub struct CreditBalanceProjectionRow {
        pub(crate) credit_account_id: i64,
        pub(crate) revision: i64,
        pub(crate) available_amount_picos: i64,
        pub(crate) consumed_amount_picos: i64,
        pub(crate) unknown_exposure_count: i64,
        pub(crate) last_transaction_id: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = credit_operation_receipt)]
    #[diesel(primary_key(operation_id))]
    pub struct CreditOperationReceiptRow {
        pub(crate) operation_id: String,
        pub(crate) credit_account_id: i64,
        pub(crate) operation: String,
        pub(crate) amount_micros: i64,
        pub(crate) reason: String,
        pub(crate) payload_fingerprint: String,
        pub(crate) credit_transaction_id: Option<i64>,
        pub(crate) resulting_available_amount_picos: i64,
        pub(crate) projection_revision: i64,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = credit_settlement)]
    pub struct CreditSettlementRow {
        pub(crate) id: i64,
        pub(crate) request_record_id: i64,
        pub(crate) cost_fact_id: i64,
        pub(crate) credit_account_id: i64,
        pub(crate) fx_rate_fact_id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbCreditSettlementStatus)]
        #[diesel(serialize_as = crate::schema::db_enum::DbCreditSettlementStatus)]
        pub(crate) status: CreditSettlementStatus,
        pub(crate) source_currency: Option<String>,
        pub(crate) source_amount_picos: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbAccountCurrency)]
        #[diesel(serialize_as = crate::schema::db_enum::DbAccountCurrency)]
        pub(crate) account_currency: AccountCurrency,
        pub(crate) converted_amount_picos: Option<i64>,
        pub(crate) credit_transaction_id: Option<i64>,
        pub(crate) unknown_exposure_delta: i64,
        pub(crate) failure_reason: Option<String>,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = credit_replenishment_plan)]
    pub struct CreditReplenishmentPlanRow {
        pub(crate) id: i64,
        pub(crate) credit_account_id: i64,
        pub(crate) revision: i64,
        pub(crate) enabled: bool,
        pub(crate) next_scheduled_at: Option<i64>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = credit_replenishment_plan_version)]
    pub struct CreditReplenishmentPlanVersionRow {
        pub(crate) id: i64,
        pub(crate) plan_id: i64,
        pub(crate) version: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbCreditReplenishmentMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbCreditReplenishmentMode)]
        pub(crate) mode: CreditReplenishmentMode,
        pub(crate) amount_picos: i64,
        pub(crate) cap_amount_picos: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbCreditReplenishmentInterval)]
        #[diesel(serialize_as = crate::schema::db_enum::DbCreditReplenishmentInterval)]
        pub(crate) interval_kind: CreditReplenishmentInterval,
        pub(crate) timezone: String,
        pub(crate) effective_from: i64,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = credit_replenishment_cycle)]
    pub struct CreditReplenishmentCycleRow {
        pub(crate) id: i64,
        pub(crate) plan_id: i64,
        pub(crate) plan_version_id: i64,
        pub(crate) local_cycle_key: String,
        pub(crate) scheduled_at: i64,
        pub(crate) balance_before_picos: i64,
        pub(crate) balance_after_picos: i64,
        pub(crate) granted_amount_picos: i64,
        pub(crate) created_at: i64,
    }
}
