use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentSession {
    pub current_tab: Option<String>,
    pub tabs: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Agents {
    sessions: HashMap<String, AgentSession>,
}

impl Agents {
    pub fn session(&mut self, agent: &str) -> &mut AgentSession {
        self.sessions.entry(agent.to_owned()).or_default()
    }

    pub fn get(&self, agent: &str) -> Option<&AgentSession> {
        self.sessions.get(agent)
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.sessions.keys().map(String::as_str)
    }

    pub fn adopt_tab(&mut self, agent: &str, tab: &str) {
        let session = self.session(agent);
        if !session.tabs.iter().any(|known| known == tab) {
            session.tabs.push(tab.to_owned());
        }
        session.current_tab = Some(tab.to_owned());
    }

    pub fn forget_tab(&mut self, tab: &str) {
        for session in self.sessions.values_mut() {
            session.tabs.retain(|known| known != tab);
            if session.current_tab.as_deref() == Some(tab) {
                session.current_tab = session.tabs.last().cloned();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopted_tabs_become_current_and_forgetting_falls_back() {
        let mut agents = Agents::default();
        agents.adopt_tab("codex#1", "t1");
        agents.adopt_tab("codex#1", "t2");
        assert_eq!(agents.get("codex#1").unwrap().current_tab.as_deref(), Some("t2"));
        agents.forget_tab("t2");
        assert_eq!(agents.get("codex#1").unwrap().current_tab.as_deref(), Some("t1"));
        assert!(agents.get("claude#1").is_none());
    }
}
