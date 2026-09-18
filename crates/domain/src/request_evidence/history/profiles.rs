use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Encode, Decode,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpstreamProfileType {
    #[default]
    Openai,
    OpenaiCompatible,
    Gemini,
    Vertex,
    Anthropic,
    Responses,
    GeminiOpenai,
}

impl UpstreamProfileType {
    pub const ALL: [Self; 7] = [
        Self::Openai,
        Self::OpenaiCompatible,
        Self::Gemini,
        Self::Vertex,
        Self::Anthropic,
        Self::Responses,
        Self::GeminiOpenai,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_profile_discriminators_and_retired_value_rejection_are_frozen() {
        assert_eq!(UpstreamProfileType::ALL.len(), 7);
        let names = [
            "OPENAI",
            "OPENAI_COMPATIBLE",
            "GEMINI",
            "VERTEX",
            "ANTHROPIC",
            "RESPONSES",
            "GEMINI_OPENAI",
        ];
        for (index, profile) in UpstreamProfileType::ALL.into_iter().enumerate() {
            assert_eq!(
                serde_json::to_string(&profile).unwrap(),
                format!("\"{}\"", names[index])
            );
            assert_eq!(
                bincode::encode_to_vec(profile, bincode::config::standard()).unwrap(),
                vec![index as u8]
            );
        }
        assert!(serde_json::from_str::<UpstreamProfileType>("\"OLLAMA\"").is_err());
    }
}
