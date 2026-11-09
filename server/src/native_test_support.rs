//! Current-schema inputs shared by application tests.

pub(crate) const PASSWORD_VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$bmF0aXZlLXRlc3Qtc2FsdA$ETyl98CcwkAYt4F1haz4yUN5NUBFwgb56FGx4dpdKmQ";

pub(crate) async fn set_key_limit(database: &cyder_database::TestDatabase, limit: i64) {
    use cyder_database::user_key_policy::UserKeyPolicyRepository;
    let runtime = database.runtime();
    let policy = UserKeyPolicyRepository::get(&runtime).await.unwrap();
    UserKeyPolicyRepository::update(
        &runtime,
        policy.revision(),
        limit,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
}
