use super::*;

pub struct ApiKeyRepository;

impl ApiKeyRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn secret_tuple_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<(
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<i32>,
        Option<String>,
    )> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table.find(id_value).select((
                            api_key::dsl::secret_ciphertext,
                            api_key::dsl::secret_nonce,
                            api_key::dsl::secret_format_version,
                            api_key::dsl::secret_key_fingerprint,
                        ));
                        diesel_async::RunQueryDsl::first(query, &mut **conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load API key test secret tuple {id_value}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_secret_fingerprint_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
        fingerprint: String,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(api_key::table.find(id_value))
                            .set(api_key::dsl::secret_key_fingerprint.eq(Some(fingerprint)));
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map(|_| ())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to update API key test fingerprint {id_value}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn corrupt_secret_ciphertext_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<()> {
        let mut tuple = Self::secret_tuple_for_test(database, id_value).await?;
        let ciphertext = tuple
            .0
            .as_mut()
            .ok_or(PersistenceError::ApiKeySecretUnavailable)?;
        let Some(first) = ciphertext.first_mut() else {
            return Err(PersistenceError::ApiKeySecretUnavailable);
        };
        *first ^= 1;
        let ciphertext = tuple.0;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(api_key::table.find(id_value))
                            .set(api_key::dsl::secret_ciphertext.eq(ciphertext));
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map(|_| ())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to corrupt API key test ciphertext {id_value}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn load_acl_rules(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<Vec<ApiKeyAclRule>> {
        ApiKeyAclRuleRepository::list_by_api_key_id(database, id_value).await
    }

    pub async fn create_issued(
        database: &DatabaseRuntime,
        payload: &CreateApiKeyPayload,
        issuance: &ApiKeyIssuance,
        replenishment_timezone: chrono_tz::Tz,
    ) -> DbResult<ApiKeyDetail> {
        let now = Utc::now().timestamp_millis();
        let opening_amount_picos =
            ManagerAmountMicros::try_new(payload.credit_account.opening_balance_micros)
                .and_then(ManagerAmountMicros::to_picos)
                .map_err(|error| {
                    PersistenceError::ParamInvalid(Some(format!(
                        "credit_account.opening_balance_micros is invalid: {error}"
                    )))
                })?;
        let validated_plan = payload
            .credit_account
            .replenishment_plan
            .0
            .as_ref()
            .map(|plan| plan.validate_at(now, replenishment_timezone))
            .transpose()
            .map_err(|error| map_replenishment_validation(error.into()))?;
        let credit_account_id = database.id_generator().generate_id();
        let credit_currency = payload.credit_account.currency_code;
        let opening_transaction_id =
            (opening_amount_picos > 0).then(|| database.id_generator().generate_id());
        let plan_ids = validated_plan.as_ref().map(|_| {
            (
                database.id_generator().generate_id(),
                database.id_generator().generate_id(),
            )
        });
        let new_key = NewApiKey {
            id: issuance.id,
            api_key_hash: issuance.api_key_hash.clone(),
            key_prefix: issuance.key_prefix.clone(),
            key_last4: issuance.key_last4.clone(),
            name: payload.name.clone(),
            description: payload.description.clone(),
            default_action: payload
                .default_action
                .clone()
                .unwrap_or_else(default_api_key_action),
            is_enabled: payload.is_enabled.unwrap_or(true),
            expires_at: payload.expires_at,
            rate_limit_rpm: payload.rate_limit_rpm,
            max_concurrent_requests: payload.max_concurrent_requests,
            quota_daily_requests: payload.quota_daily_requests,
            quota_daily_tokens: payload.quota_daily_tokens,
            quota_monthly_tokens: payload.quota_monthly_tokens,
            deleted_at: None,
            created_at: now,
            updated_at: now,
        };
        let acl_rows = match payload.acl_rules.as_ref() {
            Some(rules) => api_key_acl_repository::map_rule_inputs(
                database.id_generator(),
                new_key.id,
                rules,
                now,
            )?,
            None => Vec::new(),
        };
        let encrypted_secret = issuance.encrypted_secret.as_ref().map(|encrypted| {
            (
                encrypted.ciphertext().to_vec(),
                encrypted.nonce().to_vec(),
                encrypted.format_version(),
                encrypted.key_fingerprint().to_string(),
            )
        });
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_admin_async_transaction!(connection as conn, {
                        let query = diesel::insert_into(api_key::table)
                            .values(NewApiKeyDb::to_db(&new_key))
                            .returning(ApiKeyDb::as_returning());
                        let inserted =
                            diesel_async::RunQueryDsl::get_result::<ApiKeyDb>(query, &mut *conn)
                                .await
                                .map(ApiKeyDb::from_db)
                                .map_err(|error| {
                                    map_write_error("Failed to create api key", error)
                                })?;

                        validate_api_key_acl_targets_async_in_tx!(conn, &acl_rows)?;
                        if let Some((ciphertext, nonce, format_version, fingerprint)) =
                            encrypted_secret
                        {
                            let query = diesel::update(
                                api_key::table.filter(api_key::dsl::id.eq(inserted.id)),
                            )
                            .set((
                                api_key::dsl::secret_ciphertext.eq(Some(ciphertext)),
                                api_key::dsl::secret_nonce.eq(Some(nonce)),
                                api_key::dsl::secret_format_version.eq(Some(format_version)),
                                api_key::dsl::secret_key_fingerprint.eq(Some(fingerprint)),
                            ));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    map_write_error("Failed to store api key secret", error)
                                })?;
                        }

                        insert_api_key_acl_rules_async_in_tx!(conn, inserted.id, &acl_rows)?;
                        let account = CreditAccountRow {
                            id: credit_account_id,
                            api_key_id: inserted.id,
                            currency: credit_currency,
                            status: CreditAccountStatus::Open,
                            revision: 0,
                            created_at: now,
                            updated_at: now,
                            closed_at: None,
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(credit_account::table)
                                .values(CreditAccountRowDb::to_db(&account)),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| {
                            map_write_error("Failed to create API key credit account", error)
                        })?;
                        if let Some(transaction_id) = opening_transaction_id {
                            let transaction = CreditTransactionRow {
                                id: transaction_id,
                                credit_account_id,
                                kind: CreditTransactionKind::OpeningGrant,
                                amount_picos: opening_amount_picos,
                                operation_id: None,
                                reason: None,
                                request_record_id: None,
                                replenishment_cycle_id: None,
                                created_at: now,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_transaction::table)
                                    .values(CreditTransactionRowDb::to_db(&transaction)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                map_write_error(
                                    "Failed to create API key opening credit transaction",
                                    error,
                                )
                            })?;
                        }
                        let projection = CreditBalanceProjectionRow {
                            credit_account_id,
                            revision: i64::from(opening_transaction_id.is_some()),
                            available_amount_picos: opening_amount_picos,
                            consumed_amount_picos: 0,
                            unknown_exposure_count: 0,
                            last_transaction_id: opening_transaction_id,
                            updated_at: now,
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(credit_balance_projection::table)
                                .values(CreditBalanceProjectionRowDb::to_db(&projection)),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| {
                            map_write_error("Failed to create API key credit projection", error)
                        })?;
                        let plan = match (validated_plan.as_ref(), plan_ids) {
                            (Some(validated), Some((plan_id, version_id))) => {
                                let plan = CreditReplenishmentPlanRow {
                                    id: plan_id,
                                    credit_account_id,
                                    revision: 1,
                                    enabled: true,
                                    next_scheduled_at: Some(validated.next_scheduled_at),
                                    created_at: now,
                                    updated_at: now,
                                };
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(credit_replenishment_plan::table)
                                        .values(CreditReplenishmentPlanRowDb::to_db(&plan)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|error| {
                                    map_write_error(
                                        "Failed to create API key replenishment plan",
                                        error,
                                    )
                                })?;
                                let version = CreditReplenishmentPlanVersionRow {
                                    id: version_id,
                                    plan_id,
                                    version: 1,
                                    mode: validated.mode,
                                    amount_picos: validated.amount_picos,
                                    cap_amount_picos: validated.cap_amount_picos,
                                    interval_kind: validated.interval,
                                    timezone: validated.timezone.clone(),
                                    effective_from: validated.effective_from,
                                    created_at: now,
                                };
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(credit_replenishment_plan_version::table)
                                        .values(CreditReplenishmentPlanVersionRowDb::to_db(
                                            &version,
                                        )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|error| {
                                    map_write_error(
                                        "Failed to create API key replenishment plan version",
                                        error,
                                    )
                                })?;
                                Some(plan)
                            }
                            (None, None) => None,
                            _ => unreachable!("validated API key plan IDs must be paired"),
                        };
                        let acl_rules = load_api_key_acl_rules_async_in_tx!(conn, inserted.id)?;
                        let summary =
                            build_credit_account_summary(&account, &projection, plan.as_ref())?;
                        Ok(build_detail(&inserted, acl_rules, summary))
                    })
                })
            })
            .await
    }

    pub async fn update_metadata(
        database: &DatabaseRuntime,
        id_value: i64,
        payload: &UpdateApiKeyMetadataPayload,
    ) -> DbResult<ApiKeyDetail> {
        let now = Utc::now().timestamp_millis();
        let update_data = UpdateApiKeyData {
            name: payload.name.clone(),
            description: payload.description.clone(),
            default_action: payload.default_action.clone(),
            is_enabled: payload.is_enabled,
            expires_at: payload.expires_at,
            rate_limit_rpm: payload.rate_limit_rpm,
            max_concurrent_requests: payload.max_concurrent_requests,
            quota_daily_requests: payload.quota_daily_requests,
            quota_daily_tokens: payload.quota_daily_tokens,
            quota_monthly_tokens: payload.quota_monthly_tokens,
        };
        let acl_rows = match payload.acl_rules.as_ref() {
            Some(rules) => Some(api_key_acl_repository::map_rule_inputs(
                database.id_generator(),
                id_value,
                rules,
                now,
            )?),
            None => None,
        };
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_admin_async_transaction!(connection as conn, {
                        if let Some(acl_rows) = acl_rows.as_ref() {
                            validate_api_key_acl_targets_async_in_tx!(conn, acl_rows)?;
                        }
                        let query = diesel::update(
                            api_key::table.filter(
                                api_key::dsl::id
                                    .eq(id_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            UpdateApiKeyDataDb::to_db(&update_data),
                            api_key::dsl::updated_at.eq(now),
                        ));
                        let updated = diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| {
                                map_write_error(
                                    &format!("Failed to update api key {}", id_value),
                                    error,
                                )
                            })?;
                        if updated == 0 {
                            return Err(PersistenceError::NotFound(Some(format!(
                                "Api key {} not found",
                                id_value
                            ))));
                        }
                        if let Some(acl_rows) = acl_rows.as_ref() {
                            let query = diesel::delete(
                                api_key_acl_rule::table
                                    .filter(api_key_acl_rule::dsl::api_key_id.eq(id_value)),
                            );
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to replace ACL rules for api key {}: {}",
                                        id_value, error
                                    )))
                                })?;
                            insert_api_key_acl_rules_async_in_tx!(conn, id_value, acl_rows)?;
                        }
                        let query = api_key::table
                            .filter(
                                api_key::dsl::id
                                    .eq(id_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            )
                            .select(ApiKeyDb::as_select());
                        let row = diesel_async::RunQueryDsl::first::<ApiKeyDb>(query, &mut *conn)
                            .await
                            .map(ApiKeyDb::from_db)
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(
                                    Some(format!("Api key {} not found", id_value)),
                                ),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to fetch api key {}: {}",
                                    id_value, other
                                ))),
                            })?;
                        let acl_rules = load_api_key_acl_rules_async_in_tx!(conn, id_value)?;
                        let credit_account =
                            load_credit_account_summary_async_in_tx!(conn, id_value);
                        Ok(build_detail(&row, acl_rules, credit_account))
                    })
                })
            })
            .await
    }

    pub async fn delete(database: &DatabaseRuntime, id_value: i64) -> DbResult<usize> {
        let now = Utc::now().timestamp_millis();
        let backend = database.backend();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_admin_async_transaction!(connection as conn, {
                        let query = diesel::update(
                            api_key::table.filter(
                                api_key::dsl::id
                                    .eq(id_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            api_key::dsl::deleted_at.eq(Some(now)),
                            api_key::dsl::is_enabled.eq(false),
                            api_key::dsl::secret_ciphertext.eq(None::<Vec<u8>>),
                            api_key::dsl::secret_nonce.eq(None::<Vec<u8>>),
                            api_key::dsl::secret_format_version.eq(None::<i32>),
                            api_key::dsl::secret_key_fingerprint.eq(None::<String>),
                            api_key::dsl::updated_at.eq(now),
                        ));
                        let updated = diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to delete api key {}: {}",
                                    id_value, error
                                )))
                            })?;
                        if updated == 0 {
                            return Err(PersistenceError::NotFound(Some(format!(
                                "Api key {} not found",
                                id_value
                            ))));
                        }
                        let query = diesel::update(
                            api_key_acl_rule::table.filter(
                                api_key_acl_rule::dsl::api_key_id
                                    .eq(id_value)
                                    .and(api_key_acl_rule::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            api_key_acl_rule::dsl::deleted_at.eq(Some(now)),
                            api_key_acl_rule::dsl::is_enabled.eq(false),
                            api_key_acl_rule::dsl::updated_at.eq(now),
                        ));
                        diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to delete ACL rules for api key {}: {}",
                                    id_value, error
                                )))
                            })?;
                        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
                            credit_account::table
                                .filter(credit_account::dsl::api_key_id.eq(id_value))
                                .select(CreditAccountRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load credit account for API key delete {}: {}",
                                id_value, error
                            )))
                        })?
                        .map(|row| row.from_db())
                        .ok_or_else(|| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "API key {} is missing its required credit account",
                                id_value
                            )))
                        })?;
                        if backend == crate::runtime::DatabaseBackendKind::Postgres {
                            let locked =
                                diesel_async::RunQueryDsl::get_result::<CreditAccountLockRow>(
                                    diesel::sql_query(format!(
                                        "SELECT id FROM credit_account WHERE id = {} FOR UPDATE",
                                        account.id
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to lock credit account for API key delete {}: {}",
                                        id_value, error
                                    )))
                                })?;
                            if locked.as_ref().map(|row| row.id) != Some(account.id) {
                                return Err(PersistenceError::DatabaseFatal(Some(format!(
                                    "API key {} credit account disappeared during delete",
                                    id_value
                                ))));
                            }
                        }
                        if account.status == CreditAccountStatus::Open {
                            let account_revision =
                                account.revision.checked_add(1).ok_or_else(|| {
                                    PersistenceError::DatabaseFatal(Some(
                                        "credit account revision overflow during API key delete"
                                            .to_string(),
                                    ))
                                })?;
                            let account_updated_at = account.updated_at.max(now);
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_account::table
                                        .filter(credit_account::dsl::id.eq(account.id))
                                        .filter(credit_account::dsl::revision.eq(account.revision)),
                                )
                                .set((
                                    credit_account::dsl::status.eq(
                                        crate::schema::db_enum::DbCreditAccountStatus::from(
                                            CreditAccountStatus::Closed,
                                        ),
                                    ),
                                    credit_account::dsl::revision.eq(account_revision),
                                    credit_account::dsl::updated_at.eq(account_updated_at),
                                    credit_account::dsl::closed_at.eq(Some(account_updated_at)),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to close credit account for API key {}: {}",
                                    id_value, error
                                )))
                            })?;
                            if affected != 1 {
                                return Err(PersistenceError::DatabaseFatal(Some(format!(
                                    "Credit account changed during API key delete {}",
                                    id_value
                                ))));
                            }
                        }
                        let plan =
                            diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanRowDb>(
                                credit_replenishment_plan::table
                                    .filter(
                                        credit_replenishment_plan::dsl::credit_account_id
                                            .eq(account.id),
                                    )
                                    .select(CreditReplenishmentPlanRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load replenishment plan for API key delete {}: {}",
                                    id_value, error
                                )))
                            })?
                            .map(|row| row.from_db());
                        if let Some(plan) = plan.filter(|plan| plan.enabled) {
                            let revision = plan.revision.checked_add(1).ok_or_else(|| {
                                PersistenceError::DatabaseFatal(Some(
                                    "replenishment plan revision overflow during API key delete"
                                        .to_string(),
                                ))
                            })?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_replenishment_plan::table
                                        .filter(credit_replenishment_plan::dsl::id.eq(plan.id))
                                        .filter(
                                            credit_replenishment_plan::dsl::revision
                                                .eq(plan.revision),
                                        ),
                                )
                                .set((
                                    credit_replenishment_plan::dsl::revision.eq(revision),
                                    credit_replenishment_plan::dsl::enabled.eq(false),
                                    credit_replenishment_plan::dsl::next_scheduled_at
                                        .eq(None::<i64>),
                                    credit_replenishment_plan::dsl::updated_at
                                        .eq(plan.updated_at.max(now)),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to disable replenishment plan for API key {}: {}",
                                    id_value, error
                                )))
                            })?;
                            if affected != 1 {
                                return Err(PersistenceError::DatabaseFatal(Some(format!(
                                    "Replenishment plan changed during API key delete {}",
                                    id_value
                                ))));
                            }
                        }
                        Ok(1)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_test_aggregate(
        database: &DatabaseRuntime,
        payload: &CreateApiKeyPayload,
    ) -> DbResult<ApiKeyDetailWithSecret> {
        let secret = generate_api_key_secret();
        let issuance = ApiKeyIssuance::new(database.id_generator().generate_id(), &secret, None);
        let detail = Self::create_issued(database, payload, &issuance, chrono_tz::UTC).await?;
        let row = Self::get_by_id(database, detail.id).await?;
        Ok(ApiKeyDetailWithSecret {
            detail,
            reveal: build_reveal(&row, secret, false),
        })
    }

    pub async fn rotate_issued(
        database: &DatabaseRuntime,
        id_value: i64,
        issuance: &ApiKeyIssuance,
    ) -> DbResult<ApiKey> {
        let now = Utc::now().timestamp_millis();
        let api_key_hash = issuance.api_key_hash.clone();
        let key_prefix = issuance.key_prefix.clone();
        let key_last4 = issuance.key_last4.clone();
        let (ciphertext, nonce, format_version, fingerprint) = issuance
            .encrypted_secret
            .as_ref()
            .map(|encrypted| {
                (
                    Some(encrypted.ciphertext().to_vec()),
                    Some(encrypted.nonce().to_vec()),
                    Some(encrypted.format_version()),
                    Some(encrypted.key_fingerprint().to_string()),
                )
            })
            .unwrap_or((None, None, None, None));
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            api_key::table.filter(
                                api_key::dsl::id
                                    .eq(id_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            api_key::dsl::api_key_hash.eq(api_key_hash),
                            api_key::dsl::key_prefix.eq(key_prefix),
                            api_key::dsl::key_last4.eq(key_last4),
                            api_key::dsl::secret_ciphertext.eq(ciphertext),
                            api_key::dsl::secret_nonce.eq(nonce),
                            api_key::dsl::secret_format_version.eq(format_version),
                            api_key::dsl::secret_key_fingerprint.eq(fingerprint),
                            api_key::dsl::updated_at.eq(now),
                        ))
                        .returning(ApiKeyDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ApiKeyDb>(query, &mut **conn)
                            .await
                            .map(ApiKeyDb::from_db)
                            .map_err(|error| {
                                map_write_error(
                                    &format!("Failed to rotate api key {}", id_value),
                                    error,
                                )
                            })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn rotate_key(database: &DatabaseRuntime, id_value: i64) -> DbResult<ApiKeyReveal> {
        let secret = generate_api_key_secret();
        let issuance = ApiKeyIssuance::new(id_value, &secret, None);
        let rotated = Self::rotate_issued(database, id_value, &issuance).await?;
        Ok(build_reveal(&rotated, secret, false))
    }

    pub async fn list_reveal_metadata(
        database: &DatabaseRuntime,
    ) -> DbResult<Vec<ApiKeyRevealMetadata>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_credit_async_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(api_key::dsl::deleted_at.is_null())
                            .select((
                                api_key::dsl::id,
                                api_key::dsl::secret_ciphertext.is_not_null(),
                                api_key::dsl::secret_nonce.is_not_null(),
                                api_key::dsl::secret_format_version.is_not_null(),
                                api_key::dsl::secret_key_fingerprint,
                            ));
                        let rows: Vec<(i64, bool, bool, bool, Option<String>)> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to load api key reveal metadata: {error}"
                                    )))
                                })?;
                        Ok(rows
                            .into_iter()
                            .map(
                                |(id, has_ciphertext, has_nonce, has_version, fingerprint)| {
                                    ApiKeyRevealMetadata {
                                        id,
                                        secret_tuple_complete: has_ciphertext
                                            && has_nonce
                                            && has_version
                                            && fingerprint.is_some(),
                                        secret_key_fingerprint: fingerprint,
                                    }
                                },
                            )
                            .collect())
                    })
                })
            })
            .await
    }

    pub async fn get_reveal_metadata(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<ApiKeyRevealMetadata> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(
                                api_key::dsl::id
                                    .eq(id_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            )
                            .select((
                                api_key::dsl::id,
                                api_key::dsl::secret_ciphertext.is_not_null(),
                                api_key::dsl::secret_nonce.is_not_null(),
                                api_key::dsl::secret_format_version.is_not_null(),
                                api_key::dsl::secret_key_fingerprint,
                            ));
                        let row: Result<(i64, bool, bool, bool, Option<String>), _> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        let (id, has_ciphertext, has_nonce, has_version, fingerprint) = row
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(
                                    Some(format!("Api key {id_value} not found")),
                                ),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load api key reveal metadata {id_value}: {other}"
                                ))),
                            })?;
                        Ok(ApiKeyRevealMetadata {
                            id,
                            secret_tuple_complete: has_ciphertext
                                && has_nonce
                                && has_version
                                && fingerprint.is_some(),
                            secret_key_fingerprint: fingerprint,
                        })
                    })
                })
            })
            .await
    }

    pub async fn get_stored_secret(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<ApiKeyStoredSecret> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(
                                api_key::dsl::id
                                    .eq(id_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            )
                            .select((
                                api_key::dsl::id,
                                api_key::dsl::name,
                                api_key::dsl::key_prefix,
                                api_key::dsl::key_last4,
                                api_key::dsl::updated_at,
                                api_key::dsl::secret_ciphertext,
                                api_key::dsl::secret_nonce,
                                api_key::dsl::secret_format_version,
                                api_key::dsl::secret_key_fingerprint,
                            ));
                        let row = diesel_async::RunQueryDsl::first::<(
                            i64,
                            String,
                            String,
                            String,
                            i64,
                            Option<Vec<u8>>,
                            Option<Vec<u8>>,
                            Option<i32>,
                            Option<String>,
                        )>(query, &mut **conn)
                        .await
                        .map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                format!("Api key {id_value} not found"),
                            )),
                            other => PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load api key secret {id_value}: {other}"
                            ))),
                        })?;
                        let (
                            id,
                            name,
                            key_prefix,
                            key_last4,
                            updated_at,
                            ciphertext,
                            nonce,
                            format_version,
                            key_fingerprint,
                        ) = row;
                        let envelope = StoredSecretEnvelope::try_from_optional_parts(
                            ciphertext,
                            nonce,
                            format_version,
                            key_fingerprint,
                        )
                        .ok()
                        .flatten()
                        .ok_or(PersistenceError::ApiKeySecretUnavailable)?;
                        Ok(ApiKeyStoredSecret {
                            id,
                            name,
                            key_prefix,
                            key_last4,
                            updated_at,
                            envelope,
                        })
                    })
                })
            })
            .await
    }

    pub async fn get_detail(database: &DatabaseRuntime, id_value: i64) -> DbResult<ApiKeyDetail> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    match connection {
                        crate::runtime::RuntimeConnection::Postgres(conn) => {
                            use self::_postgres_model::*;
                            use crate::_postgres_schema::*;
                            use crate::api_key_acl_rule::_postgres_model::*;
                            use crate::credit::_postgres_model::*;
                            use diesel::prelude::*;
                            let query = api_key::table
                                .filter(
                                    api_key::dsl::id
                                        .eq(id_value)
                                        .and(api_key::dsl::deleted_at.is_null()),
                                )
                                .select(ApiKeyDb::as_select());
                            let row =
                                diesel_async::RunQueryDsl::first::<ApiKeyDb>(query, &mut **conn)
                                    .await
                                    .map(ApiKeyDb::from_db)
                                    .map_err(|error| match error {
                                        diesel::result::Error::NotFound => {
                                            PersistenceError::NotFound(Some(format!(
                                                "Api key {} not found",
                                                id_value
                                            )))
                                        }
                                        other => PersistenceError::DatabaseFatal(Some(format!(
                                            "Failed to fetch api key {}: {}",
                                            id_value, other
                                        ))),
                                    })?;
                            let rules = load_api_key_acl_rules_async_in_tx!(conn, id_value)?;
                            let credit_account =
                                load_credit_account_summary_async_in_tx!(conn, id_value);
                            Ok(build_detail(&row, rules, credit_account))
                        }
                        crate::runtime::RuntimeConnection::Sqlite(conn) => {
                            use self::_sqlite_model::*;
                            use crate::_sqlite_schema::*;
                            use crate::api_key_acl_rule::_sqlite_model::*;
                            use crate::credit::_sqlite_model::*;
                            use diesel::prelude::*;
                            let query = api_key::table
                                .filter(
                                    api_key::dsl::id
                                        .eq(id_value)
                                        .and(api_key::dsl::deleted_at.is_null()),
                                )
                                .select(ApiKeyDb::as_select());
                            let row =
                                diesel_async::RunQueryDsl::first::<ApiKeyDb>(query, &mut **conn)
                                    .await
                                    .map(ApiKeyDb::from_db)
                                    .map_err(|error| match error {
                                        diesel::result::Error::NotFound => {
                                            PersistenceError::NotFound(Some(format!(
                                                "Api key {} not found",
                                                id_value
                                            )))
                                        }
                                        other => PersistenceError::DatabaseFatal(Some(format!(
                                            "Failed to fetch api key {}: {}",
                                            id_value, other
                                        ))),
                                    })?;
                            let rules = load_api_key_acl_rules_async_in_tx!(conn, id_value)?;
                            let credit_account =
                                load_credit_account_summary_async_in_tx!(conn, id_value);
                            Ok(build_detail(&row, rules, credit_account))
                        }
                    }
                })
            })
            .await
    }

    pub async fn list_summary(database: &DatabaseRuntime) -> DbResult<Vec<ApiKeySummary>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_credit_async_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(api_key::dsl::deleted_at.is_null())
                            .order(api_key::dsl::created_at.desc())
                            .select(ApiKeyDb::as_select());
                        let rows: Vec<ApiKeyDb> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to list api keys: {}",
                                        error
                                    )))
                                })?;
                        let mut summaries = Vec::with_capacity(rows.len());
                        for row in rows.into_iter().map(ApiKeyDb::from_db) {
                            let credit_account =
                                load_credit_account_summary_async_in_tx!(conn, row.id);
                            summaries.push(build_summary(&row, credit_account));
                        }
                        Ok(summaries)
                    })
                })
            })
            .await
    }

    pub async fn list_all_active(database: &DatabaseRuntime) -> DbResult<Vec<ApiKey>> {
        let now = Utc::now().timestamp_millis();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(
                                api_key::dsl::deleted_at
                                    .is_null()
                                    .and(api_key::dsl::is_enabled.eq(true))
                                    .and(
                                        api_key::dsl::expires_at
                                            .is_null()
                                            .or(api_key::dsl::expires_at.gt(now)),
                                    ),
                            )
                            .order(api_key::dsl::created_at.desc())
                            .select(ApiKeyDb::as_select());
                        let rows: Vec<ApiKeyDb> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to list active api keys: {}",
                                        error
                                    )))
                                })?;

                        Ok(rows.into_iter().map(ApiKeyDb::from_db).collect())
                    })
                })
            })
            .await
    }

    /// Lists every non-deleted API key for runtime explain snapshots.
    ///
    /// Unlike request admission, Availability must retain disabled and expired
    /// keys so their configured blockers can be explained without a live DB
    /// lookup on the Manager read path.
    pub async fn list_all_undeleted(database: &DatabaseRuntime) -> DbResult<Vec<ApiKey>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(api_key::dsl::deleted_at.is_null())
                            .order((api_key::dsl::created_at.desc(), api_key::dsl::id.desc()))
                            .select(ApiKeyDb::as_select());
                        let rows: Vec<ApiKeyDb> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to list undeleted api keys: {error}"
                                    )))
                                })?;

                        Ok(rows.into_iter().map(ApiKeyDb::from_db).collect())
                    })
                })
            })
            .await
    }

    pub async fn get_by_id(database: &DatabaseRuntime, id_value: i64) -> DbResult<ApiKey> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(
                                api_key::dsl::id
                                    .eq(id_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            )
                            .select(ApiKeyDb::as_select());
                        let result: Result<ApiKeyDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        result.map(ApiKeyDb::from_db).map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                format!("Api key {} not found", id_value),
                            )),
                            other => PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to fetch api key {}: {}",
                                id_value, other
                            ))),
                        })
                    })
                })
            })
            .await
    }

    pub async fn get_by_hash(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> DbResult<ApiKey> {
        let api_key_hash_value = api_key_hash_value.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(
                                api_key::dsl::api_key_hash
                                    .eq(&api_key_hash_value)
                                    .and(api_key::dsl::deleted_at.is_null()),
                            )
                            .select(ApiKeyDb::as_select());
                        let result: Result<ApiKeyDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        result.map(ApiKeyDb::from_db).map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                "Api key hash not found".to_string(),
                            )),
                            other => PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to fetch api key by hash: {}",
                                other
                            ))),
                        })
                    })
                })
            })
            .await
    }

    pub async fn get_active_by_hash(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> DbResult<ApiKey> {
        let api_key_hash_value = api_key_hash_value.to_string();
        let now = Utc::now().timestamp_millis();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key::table
                            .filter(
                                api_key::dsl::api_key_hash
                                    .eq(&api_key_hash_value)
                                    .and(api_key::dsl::deleted_at.is_null())
                                    .and(api_key::dsl::is_enabled.eq(true))
                                    .and(
                                        api_key::dsl::expires_at
                                            .is_null()
                                            .or(api_key::dsl::expires_at.gt(now)),
                                    ),
                            )
                            .select(ApiKeyDb::as_select());
                        let result: Result<ApiKeyDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        result.map(ApiKeyDb::from_db).map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                format!("Api key hash {} not found", api_key_hash_value),
                            )),
                            other => PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to fetch api key by hash: {}",
                                other
                            ))),
                        })
                    })
                })
            })
            .await
    }
}
