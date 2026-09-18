use crate::{
    channel::{
        ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
    },
    enums::ModelKind,
};

pub(crate) fn channel_identity(kind: ModelKind) -> FrozenChannelApiIdentity {
    let (channel_type, api_id, request_contract) = match kind {
        ModelKind::Chat => (
            ChannelType::Openai,
            ChannelApiId::Responses,
            ApiRequestContractId::Responses,
        ),
        ModelKind::Embedding => (
            ChannelType::Openai,
            ChannelApiId::Embeddings,
            ApiRequestContractId::OpenaiEmbeddings,
        ),
        ModelKind::Rerank => (
            ChannelType::OpenaiCompatible,
            ChannelApiId::Rerank,
            ApiRequestContractId::CompatibleRerank,
        ),
    };
    FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 11,
        model_id: 2,
        model_version_id: 22,
        api: ChannelApiIdentity {
            channel_type,
            api_id,
        },
        request_contract,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap()
}
