use super::*;

impl CreditAccountRepository {
    /// Reads the frozen pre-User account contract for historical fixtures.
    /// Current balance authentication uses UserKeyRepository and the User wallet.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn load_api_key_balance_snapshot(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> Result<Option<ApiKeyAccountBalanceSnapshot>, CreditAccountRepositoryError> {
        type BalanceRow = (
            i64,
            String,
            bool,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<i64>,
        );

        let hash = api_key_hash_value.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row = diesel_async::RunQueryDsl::first::<BalanceRow>(
                            api_key_credential::table
                                .inner_join(
                                    api_key::table
                                        .on(api_key::dsl::id
                                            .eq(api_key_credential::dsl::api_key_id)),
                                )
                                .inner_join(api_key_version::table.on(
                                    api_key_version::dsl::id.eq(api_key::dsl::current_version_id),
                                ))
                                .left_join(
                                    credit_account::table
                                        .on(credit_account::dsl::api_key_id.eq(api_key::dsl::id)),
                                )
                                .left_join(
                                    credit_balance_projection::table
                                        .on(credit_balance_projection::dsl::credit_account_id
                                            .eq(credit_account::dsl::id)),
                                )
                                .filter(api_key_credential::dsl::api_key_hash.eq(hash))
                                .filter(api_key_credential::dsl::revoked_at.is_null())
                                .select((
                                    api_key::dsl::id,
                                    api_key_version::dsl::name,
                                    api_key_version::dsl::is_enabled,
                                    api_key_version::dsl::expires_at,
                                    api_key::dsl::deleted_at,
                                    credit_account::dsl::id.nullable(),
                                    credit_account::dsl::api_key_id.nullable(),
                                    credit_account::dsl::currency_code.nullable(),
                                    credit_account::dsl::status.nullable(),
                                    credit_account::dsl::revision.nullable(),
                                    credit_account::dsl::created_at.nullable(),
                                    credit_account::dsl::updated_at.nullable(),
                                    credit_account::dsl::closed_at.nullable(),
                                    credit_balance_projection::dsl::credit_account_id.nullable(),
                                    credit_balance_projection::dsl::revision.nullable(),
                                    credit_balance_projection::dsl::available_amount_picos
                                        .nullable(),
                                    credit_balance_projection::dsl::consumed_amount_picos
                                        .nullable(),
                                    credit_balance_projection::dsl::unknown_exposure_count
                                        .nullable(),
                                    credit_balance_projection::dsl::updated_at.nullable(),
                                )),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| {
                            db_error("load API key account balance snapshot", source)
                        })?;

                        Ok(row.map(decode_api_key_balance_row))
                    })
                })
            })
            .await
    }

    pub async fn create(
        database: &DatabaseRuntime,
        input: CreateCreditAccountInput,
    ) -> Result<CreditAccountSnapshot, CreditAccountRepositoryError> {
        validate_positive_id(input.account_id, "account_id must be positive")?;
        validate_positive_id(input.api_key_id, "api_key_id must be positive")?;
        validate_timestamp(input.created_at)?;
        if input.opening_amount_picos < 0 {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "opening amount must be non-negative",
            ));
        }
        if input.opening_amount_picos > 0 {
            CreditBalanceProjection::default().apply_transaction(
                CreditTransactionKind::OpeningGrant,
                input.opening_amount_picos,
            )?;
        }

        let opening_transaction_id =
            (input.opening_amount_picos > 0).then(|| database.id_generator().generate_id());
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(ACCOUNT_LOCK_NAMESPACE, input.api_key_id)
                            );
                            if backend == DatabaseBackendKind::Postgres {
                                let locked = diesel_async::RunQueryDsl::get_result::<IdLockRow>(
                                    diesel::sql_query(format!(
                                        "SELECT id FROM api_key WHERE id = {} FOR UPDATE",
                                        input.api_key_id
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("lock API key for CreditAccount create", source)
                                })?;
                                if locked.as_ref().map(|row| row.id) != Some(input.api_key_id) {
                                    return Err(CreditAccountRepositoryError::ApiKeyNotFound(
                                        input.api_key_id,
                                    ));
                                }
                            }
                            let api_key_exists = diesel_async::RunQueryDsl::first::<i64>(
                                api_key::table
                                    .filter(api_key::dsl::id.eq(input.api_key_id))
                                    .select(api_key::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("find API key for CreditAccount create", source)
                            })?
                            .is_some();
                            if !api_key_exists {
                                return Err(CreditAccountRepositoryError::ApiKeyNotFound(
                                    input.api_key_id,
                                ));
                            }
                            let existing = diesel_async::RunQueryDsl::first::<i64>(
                                credit_account::table
                                    .filter(credit_account::dsl::api_key_id.eq(input.api_key_id))
                                    .select(credit_account::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find CreditAccount by API key", source))?;
                            if existing.is_some() {
                                return Err(CreditAccountRepositoryError::AccountAlreadyExists(
                                    input.api_key_id,
                                ));
                            }

                            let account = CreditAccountRow {
                                id: input.account_id,
                                api_key_id: input.api_key_id,
                                currency_code: input.currency,
                                status: CreditAccountStatus::Open,
                                revision: 0,
                                created_at: input.created_at,
                                updated_at: input.created_at,
                                closed_at: None,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_account::table)
                                    .values(CreditAccountRowDb::to_db(&account)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CreditAccount", source))?;

                            if let Some(transaction_id) = opening_transaction_id {
                                let transaction = CreditTransactionRow {
                                    id: transaction_id,
                                    credit_account_id: input.account_id,
                                    kind: CreditTransactionKind::OpeningGrant,
                                    amount_picos: input.opening_amount_picos,
                                    manager_operation_id: None,
                                    request_record_id: None,
                                    replenishment_cycle_id: None,
                                    created_at: input.created_at,
                                };
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(credit_transaction::table)
                                        .values(CreditTransactionRowDb::to_db(&transaction)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert opening CreditTransaction", source)
                                })?;
                            }

                            let projection = CreditBalanceProjectionRow {
                                credit_account_id: input.account_id,
                                revision: i64::from(opening_transaction_id.is_some()),
                                available_amount_picos: input.opening_amount_picos,
                                consumed_amount_picos: 0,
                                unknown_exposure_count: 0,
                                updated_at: input.created_at,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_balance_projection::table)
                                    .values(CreditBalanceProjectionRowDb::to_db(&projection)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CreditBalanceProjection", source))?;
                            decode_account(account, projection)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<Option<CreditAccountSnapshot>, CreditAccountRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
                            credit_account::table
                                .filter(credit_account::dsl::id.eq(account_id))
                                .select(CreditAccountRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CreditAccount", source))?
                        .map(|row| row.from_db());
                        let Some(account) = account else {
                            return Ok(None);
                        };
                        let projection =
                            diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
                                credit_balance_projection::table
                                    .filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditBalanceProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load CreditAccount projection", source))?
                            .map(|row| row.from_db())
                            .ok_or_else(|| integrity("CreditAccount is missing its projection"))?;
                        decode_account(account, projection).map(Some)
                    })
                })
            })
            .await
    }

    pub async fn load_by_api_key(
        database: &DatabaseRuntime,
        api_key_id: i64,
    ) -> Result<Option<CreditAccountSnapshot>, CreditAccountRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
                            credit_account::table
                                .filter(credit_account::dsl::api_key_id.eq(api_key_id))
                                .select(CreditAccountRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CreditAccount by API key", source))?
                        .map(|row| row.from_db());
                        let Some(account) = account else {
                            return Ok(None);
                        };
                        let account_id = account.id;
                        let projection =
                            diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
                                credit_balance_projection::table
                                    .filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditBalanceProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load API key credit projection", source))?
                            .map(|row| row.from_db())
                            .ok_or_else(|| integrity("CreditAccount is missing its projection"))?;
                        decode_account(account, projection).map(Some)
                    })
                })
            })
            .await
    }

    /// Reads authoritative account/projection facts in account-ID keyset order.
    ///
    /// Runtime reconciliation must never use cache state as a source of monetary
    /// facts, so this query joins only the persisted aggregate and its projection.
    pub async fn list_runtime_snapshots(
        database: &DatabaseRuntime,
        after_account_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditAccountSnapshot>, CreditAccountRepositoryError> {
        if !(1..=CREDIT_RUNTIME_RECONCILIATION_PAGE_LIMIT).contains(&limit) {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "runtime reconciliation page limit must be between 1 and 500",
            ));
        }
        if after_account_id.is_some_and(|value| value <= 0) {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "runtime reconciliation cursor must be positive",
            ));
        }
        let after_account_id = after_account_id.unwrap_or(0);
        let limit = i64::try_from(limit).map_err(|_| {
            CreditAccountRepositoryError::InvalidInput(
                "runtime reconciliation page limit is invalid",
            )
        })?;
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let rows = diesel_async::RunQueryDsl::load::<(
                            CreditAccountRowDb,
                            CreditBalanceProjectionRowDb,
                        )>(
                            credit_account::table
                                .inner_join(credit_balance_projection::table)
                                .filter(credit_account::dsl::id.gt(after_account_id))
                                .order(credit_account::dsl::id.asc())
                                .limit(limit)
                                .select((
                                    CreditAccountRowDb::as_select(),
                                    CreditBalanceProjectionRowDb::as_select(),
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("list CreditAccount runtime snapshots", source)
                        })?;
                        rows.into_iter()
                            .map(|(account, projection)| {
                                decode_account(account.from_db(), projection.from_db())
                            })
                            .collect()
                    })
                })
            })
            .await
    }

    pub async fn close(
        database: &DatabaseRuntime,
        account_id: i64,
        closed_at: i64,
    ) -> Result<CreditAccountSnapshot, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        validate_timestamp(closed_at)?;
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(ACCOUNT_LOCK_NAMESPACE, account_id)
                            );
                            let mut account = load_locked_account!(conn, backend, account_id);
                            let projection =
                                load_locked_projection_row!(conn, backend, account_id);
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(format!(
                                        "SELECT id FROM credit_replenishment_plan WHERE credit_account_id = {} FOR UPDATE",
                                        account_id
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("lock CreditReplenishmentPlan for account close", source)
                                })?;
                            }
                            let mut plan = diesel_async::RunQueryDsl::first::<
                                CreditReplenishmentPlanRowDb,
                            >(
                                credit_replenishment_plan::table
                                    .filter(
                                        credit_replenishment_plan::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .select(CreditReplenishmentPlanRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("load CreditReplenishmentPlan for account close", source)
                            })?
                            .map(|row| row.from_db());
                            if account.status == CreditAccountStatus::Open {
                                if closed_at < account.created_at {
                                    return Err(CreditAccountRepositoryError::InvalidInput(
                                        "closed_at precedes account creation",
                                    ));
                                }
                                account.status = CreditAccountStatus::Closed;
                                account.revision = account
                                    .revision
                                    .checked_add(1)
                                    .ok_or(CreditAmountError::ArithmeticOverflow)?;
                                account.updated_at = account.updated_at.max(closed_at);
                                account.closed_at = Some(account.updated_at);
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_account::table
                                            .filter(credit_account::dsl::id.eq(account_id)),
                                    )
                                    .set((
                                        credit_account::dsl::status.eq(
                                            crate::schema::db_enum::DbCreditAccountStatus::from(
                                                account.status,
                                            ),
                                        ),
                                        credit_account::dsl::revision.eq(account.revision),
                                        credit_account::dsl::updated_at.eq(account.updated_at),
                                        credit_account::dsl::closed_at.eq(account.closed_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("close CreditAccount", source))?;
                                if affected != 1 {
                                    return Err(integrity("CreditAccount close affected no row"));
                                }
                            }
                            if let Some(plan) = plan.as_mut()
                                && plan.enabled
                            {
                                plan.revision = plan
                                    .revision
                                    .checked_add(1)
                                    .ok_or(CreditAmountError::ArithmeticOverflow)?;
                                plan.enabled = false;
                                plan.next_scheduled_at = None;
                                plan.updated_at = plan.updated_at.max(account.updated_at);
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_replenishment_plan::table
                                            .filter(
                                                credit_replenishment_plan::dsl::id.eq(plan.id),
                                            )
                                            .filter(
                                                credit_replenishment_plan::dsl::enabled.eq(true),
                                            ),
                                    )
                                    .set((
                                        credit_replenishment_plan::dsl::revision.eq(plan.revision),
                                        credit_replenishment_plan::dsl::enabled.eq(false),
                                        credit_replenishment_plan::dsl::next_scheduled_at
                                            .eq(None::<i64>),
                                        credit_replenishment_plan::dsl::updated_at
                                            .eq(plan.updated_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("stop CreditReplenishmentPlan on account close", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "CreditReplenishmentPlan close affected no row",
                                    ));
                                }
                            }
                            decode_account(account, projection)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn change_currency(
        database: &DatabaseRuntime,
        account_id: i64,
        currency: AccountCurrency,
        expected_revision: i64,
        changed_at: i64,
    ) -> Result<CreditAccountSnapshot, CreditAccountRepositoryError> {
        validate_positive_id(account_id, "account_id must be positive")?;
        validate_timestamp(changed_at)?;
        if expected_revision < 0 {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "expected_revision must be non-negative",
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            acquire_scope_lock!(
                                conn,
                                backend,
                                advisory_key(ACCOUNT_LOCK_NAMESPACE, account_id)
                            );
                            let mut account = load_locked_account!(conn, backend, account_id);
                            ensure_open(&account)?;
                            if account.revision != expected_revision {
                                return Err(
                                    CreditAccountRepositoryError::AccountRevisionConflict {
                                        expected: expected_revision,
                                        actual: account.revision,
                                    },
                                );
                            }
                            let projection = load_projection_row!(conn, account_id);
                            let transaction_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_transaction::table
                                    .filter(
                                        credit_transaction::dsl::credit_account_id.eq(account_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count CreditTransactions for currency change", source)
                            })?;
                            let settlement_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_settlement::table
                                    .filter(
                                        credit_settlement::dsl::credit_account_id.eq(account_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count CreditSettlements for currency change", source)
                            })?;
                            let cycle_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_replenishment_cycle::table
                                    .inner_join(
                                        credit_replenishment_plan::table
                                            .on(credit_replenishment_plan::dsl::id
                                                .eq(credit_replenishment_cycle::dsl::plan_id)),
                                    )
                                    .filter(
                                        credit_replenishment_plan::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count replenishment cycles for currency change", source)
                            })?;
                            let active_plan_count = diesel_async::RunQueryDsl::first::<i64>(
                                credit_replenishment_plan::table
                                    .filter(
                                        credit_replenishment_plan::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .filter(credit_replenishment_plan::dsl::enabled.eq(true))
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count active replenishment plans", source)
                            })?;
                            if transaction_count != 0
                                || settlement_count != 0
                                || cycle_count != 0
                                || active_plan_count != 0
                                || projection.revision != 0
                                || projection.available_amount_picos != 0
                                || projection.consumed_amount_picos != 0
                                || projection.unknown_exposure_count != 0
                            {
                                return Err(CreditAccountRepositoryError::CurrencyChangeBlocked);
                            }
                            if account.currency_code != currency {
                                account.revision = account
                                    .revision
                                    .checked_add(1)
                                    .ok_or(CreditAmountError::ArithmeticOverflow)?;
                                account.currency_code = currency;
                                account.updated_at = account.updated_at.max(changed_at);
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_account::table
                                            .filter(credit_account::dsl::id.eq(account_id))
                                            .filter(
                                                credit_account::dsl::revision.eq(expected_revision),
                                            ),
                                    )
                                    .set((
                                        credit_account::dsl::currency_code
                                            .eq(DbAccountCurrency::from(account.currency_code)),
                                        credit_account::dsl::revision.eq(account.revision),
                                        credit_account::dsl::updated_at.eq(account.updated_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("change CreditAccount currency", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "CreditAccount currency update affected no row",
                                    ));
                                }
                            }
                            decode_account(account, projection)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn list_transactions(
        database: &DatabaseRuntime,
        account_id: i64,
        cursor: Option<CreditTransactionCursor>,
        limit: usize,
    ) -> Result<CreditTransactionPage, CreditAccountRepositoryError> {
        if !(1..=MAX_PAGE_LIMIT).contains(&limit) {
            return Err(CreditAccountRepositoryError::InvalidInput(
                "transaction page limit must be between 1 and 200",
            ));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        if let Some(cursor) = cursor {
                            let exact = diesel_async::RunQueryDsl::first::<(i64, i64)>(
                                credit_transaction::table
                                    .filter(
                                        credit_transaction::dsl::credit_account_id.eq(account_id),
                                    )
                                    .filter(credit_transaction::dsl::id.eq(cursor.id))
                                    .filter(
                                        credit_transaction::dsl::created_at.eq(cursor.created_at),
                                    )
                                    .select((
                                        credit_transaction::dsl::created_at,
                                        credit_transaction::dsl::id,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("validate CreditTransaction cursor", source)
                            })?;
                            if exact.is_none() {
                                return Err(CreditAccountRepositoryError::CursorNotFound);
                            }
                        }
                        let mut query = credit_transaction::table
                            .filter(credit_transaction::dsl::credit_account_id.eq(account_id))
                            .into_boxed();
                        if let Some(cursor) = cursor {
                            query = query.filter(
                                credit_transaction::dsl::created_at
                                    .lt(cursor.created_at)
                                    .or(credit_transaction::dsl::created_at
                                        .eq(cursor.created_at)
                                        .and(credit_transaction::dsl::id.lt(cursor.id))),
                            );
                        }
                        let fetch_limit = i64::try_from(limit + 1).map_err(|_| {
                            CreditAccountRepositoryError::InvalidInput("page limit")
                        })?;
                        let rows = diesel_async::RunQueryDsl::load::<CreditTransactionRowDb>(
                            query
                                .order((
                                    credit_transaction::dsl::created_at.desc(),
                                    credit_transaction::dsl::id.desc(),
                                ))
                                .limit(fetch_limit)
                                .select(CreditTransactionRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("list CreditTransactions", source))?;
                        let has_more = rows.len() > limit;
                        let rows = rows
                            .into_iter()
                            .take(limit)
                            .map(|row| row.from_db())
                            .collect::<Vec<_>>();
                        let operation_ids = rows
                            .iter()
                            .filter_map(|row| row.manager_operation_id.clone())
                            .collect::<Vec<_>>();
                        let reasons = if operation_ids.is_empty() {
                            std::collections::HashMap::new()
                        } else {
                            diesel_async::RunQueryDsl::load::<(String, String)>(
                                credit_adjustment_receipt::table
                                    .filter(
                                        credit_adjustment_receipt::dsl::credit_account_id
                                            .eq(account_id),
                                    )
                                    .filter(
                                        credit_adjustment_receipt::dsl::operation_id
                                            .eq_any(&operation_ids),
                                    )
                                    .select((
                                        credit_adjustment_receipt::dsl::operation_id,
                                        credit_adjustment_receipt::dsl::reason,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("batch load CreditAdjustmentReceipt reasons", source)
                            })?
                            .into_iter()
                            .collect::<std::collections::HashMap<_, _>>()
                        };
                        let mut items =
                            rows.into_iter()
                                .map(|row| {
                                    let reason = row.manager_operation_id.as_ref().and_then(
                                        |operation_id| reasons.get(operation_id).cloned(),
                                    );
                                    decode_transaction(row, reason)
                                })
                                .collect::<Result<Vec<_>, _>>()?;
                        let next_cursor = has_more.then(|| items.last()).flatten().map(|item| {
                            CreditTransactionCursor {
                                created_at: item.created_at,
                                id: item.id,
                            }
                        });
                        Ok(CreditTransactionPage {
                            items: std::mem::take(&mut items),
                            next_cursor,
                        })
                    })
                })
            })
            .await
    }
}

#[cfg(any(test, feature = "test-support"))]
fn decode_api_key_balance_row(
    row: (
        i64,
        String,
        bool,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
    ),
) -> ApiKeyAccountBalanceSnapshot {
    let (
        api_key_id,
        name,
        is_enabled,
        expires_at,
        deleted_at,
        account_id,
        account_api_key_id,
        currency,
        status,
        account_revision,
        account_created_at,
        account_updated_at,
        account_closed_at,
        projection_account_id,
        projection_revision,
        available_amount_picos,
        consumed_amount_picos,
        unknown_exposure_count,
        projection_updated_at,
    ) = row;

    let account = match (
        account_id,
        account_api_key_id,
        currency,
        status,
        account_revision,
        account_created_at,
        account_updated_at,
        projection_account_id,
        projection_revision,
        available_amount_picos,
        consumed_amount_picos,
        unknown_exposure_count,
        projection_updated_at,
    ) {
        (
            Some(account_id),
            Some(account_api_key_id),
            Some(currency),
            Some(status),
            Some(account_revision),
            Some(account_created_at),
            Some(account_updated_at),
            Some(projection_account_id),
            Some(projection_revision),
            Some(available_amount_picos),
            Some(consumed_amount_picos),
            Some(unknown_exposure_count),
            Some(projection_updated_at),
        ) if api_key_id > 0
            && account_id > 0
            && account_api_key_id == api_key_id
            && projection_account_id == account_id
            && account_revision >= 0
            && projection_revision >= 0
            && account_created_at >= 0
            && account_updated_at >= account_created_at
            && consumed_amount_picos >= 0
            && unknown_exposure_count >= 0
            && projection_updated_at >= 0
            && status == "OPEN"
            && account_closed_at.is_none() =>
        {
            currency
                .parse::<AccountCurrency>()
                .ok()
                .map(|currency| AccountBalanceSnapshot {
                    currency,
                    available_amount_picos,
                })
        }
        _ => None,
    };

    ApiKeyAccountBalanceSnapshot {
        api_key_id,
        name,
        is_enabled,
        expires_at,
        is_deleted: deleted_at.is_some(),
        account,
    }
}
