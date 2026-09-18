use super::super::generation::r103_channels::{APIS, verify_success_cell};
use super::*;

fn postgres_channel_success_cells(channel: ChannelType) {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL").expect(
        "CYDER_TEST_POSTGRES_URL must point to the dedicated loopback PostgreSQL 17 database",
    );
    let mut cells = 0;
    for (api_channel, api, path) in APIS {
        if api_channel != channel {
            continue;
        }
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            for is_stream in [false, true] {
                // Each cell owns one runtime and completes before the next reset.
                // The existing guard validates loopback/database/user/PG17 first.
                TestDatabase::reset_dedicated_postgres17_schema(
                    &database_url,
                    "cyder_schema_test",
                    "postgres",
                );
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let case = format!(
                    "r103-pg-{}-{}-{downstream}-stream-{is_stream}",
                    channel.as_str(),
                    api.as_str()
                );
                runtime.block_on(async {
                    let context = TestDatabase::new_postgres(&database_url).await;
                    verify_success_cell(
                        context,
                        channel,
                        api,
                        path,
                        fixture.clone(),
                        is_stream,
                        case,
                    )
                    .await;
                });
                cells += 1;
            }
        }
    }
    assert_eq!(
        cells,
        if channel == ChannelType::Deepseek {
            24
        } else {
            8
        }
    );
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database; run sequentially"]
fn postgres_deepseek_three_apis_four_protocols_persist_full_financial_artifact_chain() {
    postgres_channel_success_cells(ChannelType::Deepseek);
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database; run sequentially"]
fn postgres_clinepass_four_protocols_persist_full_financial_artifact_chain() {
    postgres_channel_success_cells(ChannelType::Clinepass);
}
