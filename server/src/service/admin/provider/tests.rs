use super::*;

#[test]
fn channel_switch_impact_keeps_capabilities_and_operations_separate() {
    let impact = ChannelSwitchModelImpact {
        model_id: 3,
        capabilities: vec![
            ModelCapability::Conversation,
            ModelCapability::ImageGeneration,
        ],
        operations: vec![ChannelSwitchOperationImpact {
            operation: RequestOperation::ImageGeneration,
            channel_compatible: true,
            executable: true,
            failure_reason: None,
        }],
        model_enabled: true,
    };
    assert_eq!(impact.capabilities.len(), 2);
    assert!(impact.operations[0].executable);
}
