//! Macros expand against either native Diesel connection. The caller owns the
//! enclosing transaction and the User row before acquiring wallet/plan locks.

macro_rules! load_locked_wallet {
    ($conn:ident, $backend:expr, $user_id:expr) => {{
        let sql = if $backend == crate::runtime::DatabaseBackendKind::Postgres {
            "SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id=$1 FOR UPDATE"
        } else {
            "SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id=$1"
        };
        diesel_async::RunQueryDsl::get_result::<crate::credit_account::v2::WalletRowV2>(
            diesel::sql_query(sql).bind::<diesel::sql_types::BigInt,_>($user_id), &mut *$conn,
        ).await?.decode()?
    }};
}
pub(crate) use load_locked_wallet;

macro_rules! load_locked_plan {
    ($conn:ident, $backend:expr, $user_id:expr) => {{
        let mut sql = crate::credit_replenishment::v2::rows::PLAN_SELECT.to_owned();
        if $backend == crate::runtime::DatabaseBackendKind::Postgres {
            sql.push_str(" FOR UPDATE OF p");
        }
        diesel::OptionalExtension::optional(
            diesel_async::RunQueryDsl::get_result::<crate::credit_replenishment::v2::PlanRowV2>(
                diesel::sql_query(sql).bind::<diesel::sql_types::BigInt, _>($user_id),
                &mut *$conn,
            )
            .await,
        )?
        .map(crate::credit_replenishment::v2::PlanRowV2::decode)
        .transpose()?
    }};
}
pub(crate) use load_locked_plan;

/// The single current-cycle posting implementation, shared by creation,
/// explicit enable, User restoration and the subsequent due worker.
macro_rules! apply_transition {
    ($conn:ident, $ids:expr, $prior:expr, $version:expr, $wallet:expr, $transition:expr) => {{
        use diesel::sql_types::{BigInt, Bool, Nullable, Text};
        let prior:Option<&cyder_domain::credit::v2::CreditPlanStateV2>=$prior;
        let transition:cyder_domain::credit::v2::CreditPlanTransitionV2=$transition;
        let version:cyder_domain::credit::v2::CreditPlanVersionV2=transition.new_version.clone().unwrap_or($version);
        let plan=transition.plan;
        let wallet:cyder_domain::credit::v2::CreditWalletV2=$wallet;
        let changed=prior!=Some(&plan);
        if version.id()!=plan.current_version_id() || version.user_id()!=plan.user_id() || wallet.user_id()!=plan.user_id() {
            return Err(cyder_domain::credit::v2::CreditErrorV2::Integrity("plan mutation owner").into());
        }
        if let Some(v)=transition.new_version {
            let rules=v.rules();let terms=rules.terms();
            diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO credit_replenishment_plan_version(id,user_id,mode,amount_picos,cap_amount_picos,interval_kind,timezone,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind::<BigInt,_>(v.id()).bind::<BigInt,_>(v.user_id()).bind::<Text,_>(match terms.mode() {cyder_domain::credit::CreditReplenishmentMode::FixedGrant=>"FIXED_GRANT",cyder_domain::credit::CreditReplenishmentMode::TopUpTo=>"TOP_UP_TO"}).bind::<BigInt,_>(terms.amount_picos()).bind::<Nullable<BigInt>,_>(terms.cap_amount_picos()).bind::<Text,_>(match rules.interval(){cyder_domain::credit::CreditReplenishmentInterval::Daily=>"DAILY",cyder_domain::credit::CreditReplenishmentInterval::Weekly=>"WEEKLY",cyder_domain::credit::CreditReplenishmentInterval::Monthly=>"MONTHLY"}).bind::<Text,_>(rules.timezone().name()).bind::<BigInt,_>(v.created_at()),&mut *$conn).await?;
        }
        let key=plan.last_processed_cycle_key().map(ToString::to_string);
        if let Some(previous)=prior {
            if changed {
                let affected=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE credit_replenishment_plan SET current_version_id=$1,revision=$2,enabled=$3,last_processed_cycle_key=$4,next_scheduled_at=$5,updated_at=$6 WHERE user_id=$7 AND revision=$8 AND current_version_id=$9")
                    .bind::<BigInt,_>(plan.current_version_id()).bind::<BigInt,_>(plan.revision()).bind::<Bool,_>(plan.enabled()).bind::<Nullable<Text>,_>(&key).bind::<Nullable<BigInt>,_>(plan.next_scheduled_at()).bind::<BigInt,_>(plan.updated_at()).bind::<BigInt,_>(plan.user_id()).bind::<BigInt,_>(previous.revision()).bind::<BigInt,_>(previous.current_version_id()),&mut *$conn).await?;
                if affected!=1 {return Err(cyder_domain::credit::v2::CreditErrorV2::Conflict.into());}
            }
        } else {
            diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO credit_replenishment_plan(user_id,current_version_id,revision,enabled,last_processed_cycle_key,next_scheduled_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind::<BigInt,_>(plan.user_id()).bind::<BigInt,_>(plan.current_version_id()).bind::<BigInt,_>(plan.revision()).bind::<Bool,_>(plan.enabled()).bind::<Nullable<Text>,_>(&key).bind::<Nullable<BigInt>,_>(plan.next_scheduled_at()).bind::<BigInt,_>(plan.created_at()).bind::<BigInt,_>(plan.updated_at()),&mut *$conn).await?;
        }
        let mut next_wallet=wallet.clone();let mut cycle=None;let mut amount=0;let mut transaction_id=None;
        if let Some(intent)=transition.execution {
            let posting=intent.post(&wallet,Some($ids.generate_id()))?;
            if let (Some(fact),Some(entry))=(posting.cycle,posting.transaction) {
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO credit_replenishment_cycle(id,user_id,plan_version_id,local_cycle_key,balance_before_picos,execution_reason,executed_at) VALUES($1,$2,$3,$4,$5,$6,$7)")
                    .bind::<BigInt,_>(fact.id()).bind::<BigInt,_>(fact.user_id()).bind::<BigInt,_>(fact.plan_version_id()).bind::<Text,_>(fact.local_cycle_key().to_string()).bind::<BigInt,_>(fact.balance_before_picos()).bind::<Text,_>(fact.execution_reason().as_str()).bind::<BigInt,_>(fact.executed_at()),&mut *$conn).await?;
                let posted_id=$ids.generate_id();
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES($1,$2,'PERIODIC_GRANT',$3,$4,$5)")
                    .bind::<BigInt,_>(posted_id).bind::<BigInt,_>(entry.user_id()).bind::<BigInt,_>(entry.amount_picos()).bind::<BigInt,_>(fact.id()).bind::<BigInt,_>(entry.created_at()),&mut *$conn).await?;
                let affected=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE credit_account SET available_amount_picos=$1,revision=$2,updated_at=$3 WHERE user_id=$4 AND revision=$5")
                    .bind::<BigInt,_>(posting.wallet.amounts().available()).bind::<BigInt,_>(posting.wallet.revision()).bind::<BigInt,_>(posting.wallet.updated_at()).bind::<BigInt,_>(wallet.user_id()).bind::<BigInt,_>(wallet.revision()),&mut *$conn).await?;
                if affected!=1 {return Err(cyder_domain::credit::v2::CreditErrorV2::Conflict.into());}
                amount=entry.amount_picos();cycle=Some(fact);transaction_id=Some(posted_id);
            }
            next_wallet=posting.wallet;
        }
        crate::credit_replenishment::v2::PlanMutationV2{previous_version_id:prior.map(|p|p.current_version_id()),previous_enabled:prior.map(|p|p.enabled()),transaction_id,snapshot:crate::credit_replenishment::v2::PlanSnapshotV2{plan,version},wallet:next_wallet,cycle,granted_amount_picos:amount,changed}
    }};
}
pub(crate) use apply_transition;

/// Called only when the enclosing User CAS changes its enabled state. A
/// failure in posting rolls back the User, policy, sessions and schedule too.
macro_rules! coordinate_user_state {
    ($conn:ident,$backend:expr,$ids:expr,$user_id:expr,$enabled:expr,$now:expr,$timezone:expr) => {{
        async {
            let wallet = $crate::credit_replenishment::v2::transaction::load_locked_wallet!(
                $conn, $backend, $user_id
            );
            let prior = $crate::credit_replenishment::v2::transaction::load_locked_plan!(
                $conn, $backend, $user_id
            );
            let result = if let Some(mut existing) = prior {
                // User restoration is also a grant entry. A paged startup
                // sweep may not yet have reached this User, so synchronize
                // under these same locks before considering the current key.
                if let Some(timezone)=$timezone {
                    if existing.version.rules().timezone()!=timezone {
                        let transition=existing.plan.sync_timezone(&existing.version,$ids.generate_id(),timezone,$enabled,$now)?;
                        let synchronized=$crate::credit_replenishment::v2::transaction::apply_transition!($conn,$ids,Some(&existing.plan),existing.version.clone(),wallet.clone(),transition);
                        existing=synchronized.snapshot;
                    }
                }
                let transition =
                    existing
                        .plan
                        .user_state_changed(&existing.version, $enabled, $now)?;
                Some(
                    $crate::credit_replenishment::v2::transaction::apply_transition!(
                        $conn,
                        $ids,
                        Some(&existing.plan),
                        existing.version,
                        wallet,
                        transition
                    ),
                )
            } else {
                None
            };
            Ok::<_, $crate::credit_replenishment::v2::PlanRepositoryErrorV2>(result)
        }
        .await
    }};
}
pub(crate) use coordinate_user_state;
