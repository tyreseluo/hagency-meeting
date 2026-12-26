use crate::memory::any;

/// One detector per room. Use the same meeting-relative clock for ASR and chat.
pub struct WakeDetector {
    aliases: Vec<String>,
    cooldown_secs: u64,
    last_wake: Option<u64>,
}
impl Default for WakeDetector {
    fn default() -> Self {
        Self::new(["claude", "参谋", "ai参谋", "agent", "智能体"], 12)
    }
}

pub(crate) fn contains_name(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name).any(|(i, _)| {
        (!name.starts_with(word) || !text[..i].ends_with(word))
            && (!name.ends_with(word) || !text[i + name.len()..].starts_with(word))
    })
}
impl WakeDetector {
    pub fn new(aliases: impl IntoIterator<Item = impl AsRef<str>>, cooldown_secs: u64) -> Self {
        let aliases = aliases
            .into_iter()
            .map(|v| v.as_ref().trim().trim_start_matches('@').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        Self {
            aliases,
            cooldown_secs,
            last_wake: None,
        }
    }

    pub fn is_query(&self, text: &str) -> bool {
        let lower = text.trim().to_lowercase();
        // A mention or a direct address is required. "Has anyone tried
        // Claude?" is a question to the room, not a request to speak.
        let addressed = self.aliases.iter().any(|alias| {
            lower.match_indices(alias).any(|(i, _)| {
                let before = lower[..i].trim_end();
                let after = &lower[i + alias.len()..];
                if alias.ends_with(|ch: char| ch.is_ascii_alphanumeric())
                    && after.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
                {
                    return false;
                }
                if before.ends_with('@') {
                    return true;
                }
                let prefix = before.trim_end_matches(['，', ',', ' ']);
                let directed = prefix.is_empty()
                    || matches!(
                        prefix,
                        "hi" | "hey" | "ok" | "hello" | "请问" | "请" | "你好" | "ai" | "问一下"
                    );
                directed
                    && !after.trim_start().starts_with('的')
                    && !after.trim_start().starts_with("api ")
            })
        });
        if !addressed {
            return false;
        }
        if any(
            &lower,
            &[
                "不用回答",
                "不要回答",
                "不用发言",
                "别说话",
                "do not answer",
                "don't answer",
            ],
        ) {
            return false;
        }
        any(
            &lower,
            &[
                "？",
                "?",
                "吗",
                "怎么看",
                "有什么",
                "如何",
                "怎么",
                "给个建议",
                "给建议",
                "总结一下",
                "分析一下",
                "给点建议",
                "给出建议",
                "请分析",
                "请总结",
                "帮我总结",
                "帮忙分析",
                "什么意见",
                "what do you",
                "your opinion",
                "please summarize",
                "please advise",
                "any suggestions",
            ],
        )
    }

    pub fn detect(
        &mut self,
        self_peer_id: &str,
        peer_id: &str,
        text: &str,
        elapsed_secs: u64,
    ) -> bool {
        peer_id != self_peer_id && self.is_query(text) && self.accept(elapsed_secs)
    }
    pub(crate) fn accept(&mut self, elapsed_secs: u64) -> bool {
        if self.last_wake.is_some_and(|t| {
            elapsed_secs.saturating_sub(t) < self.cooldown_secs || elapsed_secs < t
        }) {
            return false;
        }
        self.last_wake = Some(elapsed_secs);
        true
    }
}
