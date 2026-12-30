//! Authoritative finite state machine for the assistant runtime.
//!
//! Only this module owns and mutates [`AssistantState`]. Frontend windows
//! (`companion` and `main`) remain strictly reactive to emitted
//! `assistant:state` IPC events.

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

/// Event name emitted to all Tauri windows whenever [`AssistantState`] changes.
pub const ASSISTANT_STATE_EVENT: &str = "assistant:state";

/// How an assistant wake-up was initiated.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActivationSource {
    WakeWord,
    PushToTalk,
    Preview,
}

/// Single authoritative runtime state of the assistant.
///
/// Serializes with `{ "kind": "<variant>", ... }` to match `src/types.ts`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssistantState {
    Sleeping,
    Listening {
        source: ActivationSource,
        greeting: String,
    },
    Thinking {
        note: Option<String>,
    },
    Idea {
        message: String,
    },
    NoIdea {
        reason: String,
    },
    Speaking {
        text: String,
    },
    Error {
        message: String,
    },
}

impl AssistantState {
    /// Short stable label useful for structured tracing logs.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Sleeping => "sleeping",
            Self::Listening { .. } => "listening",
            Self::Thinking { .. } => "thinking",
            Self::Idea { .. } => "idea",
            Self::NoIdea { .. } => "no_idea",
            Self::Speaking { .. } => "speaking",
            Self::Error { .. } => "error",
        }
    }

    /// Returns `true` when the companion overlay should be visible.
    pub fn is_active(&self) -> bool {
        !matches!(self, Self::Sleeping)
    }
}

/// Inputs that drive state transitions inside [`StateMachine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FsmEvent {
    Wake {
        source: ActivationSource,
        greeting: String,
        already_listening_reply: Option<String>,
    },
    SpeechStarted {
        text: String,
    },
    StartThinking {
        note: Option<String>,
    },
    SpeechFinished {
        dismiss_to_sleep: bool,
    },
    Stop,
    Preview(AssistantState),
    Fault(String),
}

/// Concrete side effects that the runtime must execute after a state transition.
///
/// Keeping side effects declarative makes transitions 100% deterministic,
/// easy to trace, and trivial to unit test without Tauri windows or audio hardware.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateEffect {
    EmitState(AssistantState),
    ShowCompanionOnly,
    HideCompanion,
    SpeakGreeting(String),
    StopAudio,
}

/// Result of applying an [`FsmEvent`] to [`StateMachine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitionOutcome {
    pub changed: bool,
    pub state: AssistantState,
    pub effects: Vec<StateEffect>,
}

/// Single authoritative FSM instance held by the Rust runtime.
#[derive(Debug)]
pub struct StateMachine {
    current: AssistantState,
    last_listening: Option<(ActivationSource, String)>,
}

impl Default for StateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl StateMachine {
    pub fn new() -> Self {
        Self {
            current: AssistantState::Sleeping,
            last_listening: None,
        }
    }

    pub fn current(&self) -> AssistantState {
        self.current.clone()
    }

    /// Applies an event according to the state transition table and returns
    /// the resulting state along with ordered side effects to execute.
    pub fn apply(&mut self, event: FsmEvent) -> TransitionOutcome {
        let from = self.current.kind_name();

        match event {
            FsmEvent::Wake {
                source,
                greeting,
                already_listening_reply,
            } => {
                // If Jarvis is already Listening and the user repeats the wake phrase
                // (e.g., didn't notice it was awake), reassure them immediately.
                if matches!(self.current, AssistantState::Listening { .. })
                    && source == ActivationSource::WakeWord
                {
                    let reply = already_listening_reply
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "I am here with you, Sir.".to_string());
                    let next = AssistantState::Listening {
                        source: source.clone(),
                        greeting: reply.clone(),
                    };
                    self.last_listening = Some((source.clone(), reply.clone()));
                    self.current = next.clone();

                    info!(
                        target: "jarvis::fsm",
                        from,
                        to = self.current.kind_name(),
                        "wake phrase repeated while listening; acknowledging user"
                    );

                    return TransitionOutcome {
                        changed: true,
                        state: next.clone(),
                        effects: vec![
                            StateEffect::ShowCompanionOnly,
                            StateEffect::EmitState(next),
                            StateEffect::SpeakGreeting(reply),
                        ],
                    };
                }

                // Ignore duplicate wake-word triggers ONLY while actively mid-speech or mid-thought
                // so the assistant never interrupts itself, while allowing immediate recovery from
                // Error (red), NoIdea, Idea, or Sleeping states!
                if matches!(
                    self.current,
                    AssistantState::Speaking { .. } | AssistantState::Thinking { .. }
                ) && source == ActivationSource::WakeWord
                {
                    debug!(
                        target: "jarvis::fsm",
                        from,
                        ?source,
                        "ignoring duplicate wake-word trigger while busy"
                    );
                    return TransitionOutcome {
                        changed: false,
                        state: self.current.clone(),
                        effects: Vec::new(),
                    };
                }

                let next = AssistantState::Listening {
                    source: source.clone(),
                    greeting: greeting.clone(),
                };
                self.last_listening = Some((source.clone(), greeting.clone()));
                self.current = next.clone();

                info!(
                    target: "jarvis::fsm",
                    from,
                    to = self.current.kind_name(),
                    ?source,
                    "assistant woke up"
                );

                TransitionOutcome {
                    changed: true,
                    state: next.clone(),
                    effects: vec![
                        StateEffect::ShowCompanionOnly,
                        StateEffect::EmitState(next),
                        StateEffect::SpeakGreeting(greeting),
                    ],
                }
            }

            FsmEvent::SpeechStarted { text } => {
                if !self.current.is_active() {
                    debug!(
                        target: "jarvis::fsm",
                        from,
                        "ignoring SpeechStarted because assistant is sleeping"
                    );
                    return TransitionOutcome {
                        changed: false,
                        state: self.current.clone(),
                        effects: Vec::new(),
                    };
                }

                let next = AssistantState::Speaking { text };
                self.current = next.clone();
                info!(
                    target: "jarvis::fsm",
                    from,
                    to = self.current.kind_name(),
                    "tts speech started"
                );

                TransitionOutcome {
                    changed: true,
                    state: next.clone(),
                    effects: vec![StateEffect::EmitState(next)],
                }
            }

            FsmEvent::StartThinking { note } => {
                if !self.current.is_active() {
                    debug!(
                        target: "jarvis::fsm",
                        from,
                        "ignoring StartThinking because assistant is sleeping"
                    );
                    return TransitionOutcome {
                        changed: false,
                        state: self.current.clone(),
                        effects: Vec::new(),
                    };
                }

                let next = AssistantState::Thinking { note };
                self.current = next.clone();
                info!(
                    target: "jarvis::fsm",
                    from,
                    to = self.current.kind_name(),
                    "processing spoken request with AI provider"
                );

                TransitionOutcome {
                    changed: true,
                    state: next.clone(),
                    effects: vec![StateEffect::EmitState(next)],
                }
            }

            FsmEvent::SpeechFinished { dismiss_to_sleep } => {
                if !matches!(self.current, AssistantState::Speaking { .. }) {
                    debug!(
                        target: "jarvis::fsm",
                        from,
                        "ignoring SpeechFinished outside speaking state"
                    );
                    return TransitionOutcome {
                        changed: false,
                        state: self.current.clone(),
                        effects: Vec::new(),
                    };
                }

                if dismiss_to_sleep {
                    self.current = AssistantState::Sleeping;
                    info!(
                        target: "jarvis::fsm",
                        from,
                        to = "sleeping",
                        "tts finished and dismissed to sleeping"
                    );
                    return TransitionOutcome {
                        changed: true,
                        state: AssistantState::Sleeping,
                        effects: vec![
                            StateEffect::HideCompanion,
                            StateEffect::EmitState(AssistantState::Sleeping),
                        ],
                    };
                }

                let (source, greeting) = self
                    .last_listening
                    .clone()
                    .unwrap_or((ActivationSource::PushToTalk, String::new()));
                let next = AssistantState::Listening { source, greeting };
                self.current = next.clone();

                info!(
                    target: "jarvis::fsm",
                    from,
                    to = self.current.kind_name(),
                    "tts finished; returned to listening"
                );

                TransitionOutcome {
                    changed: true,
                    state: next.clone(),
                    effects: vec![StateEffect::EmitState(next)],
                }
            }

            FsmEvent::Stop => {
                let was_active = self.current.is_active();
                self.current = AssistantState::Sleeping;

                info!(
                    target: "jarvis::fsm",
                    from,
                    to = "sleeping",
                    was_active,
                    "assistant stopped"
                );

                TransitionOutcome {
                    changed: was_active,
                    state: AssistantState::Sleeping,
                    effects: vec![
                        StateEffect::StopAudio,
                        StateEffect::HideCompanion,
                        StateEffect::EmitState(AssistantState::Sleeping),
                    ],
                }
            }

            FsmEvent::Preview(target) => {
                if let AssistantState::Listening { source, greeting } = &target {
                    self.last_listening = Some((source.clone(), greeting.clone()));
                }
                self.current = target.clone();

                info!(
                    target: "jarvis::fsm",
                    from,
                    to = self.current.kind_name(),
                    "preview state requested"
                );

                let mut effects = Vec::new();
                if target.is_active() {
                    effects.push(StateEffect::ShowCompanionOnly);
                } else {
                    effects.push(StateEffect::StopAudio);
                    effects.push(StateEffect::HideCompanion);
                }
                effects.push(StateEffect::EmitState(target.clone()));

                TransitionOutcome {
                    changed: true,
                    state: target,
                    effects,
                }
            }

            FsmEvent::Fault(message) => {
                warn!(
                    target: "jarvis::fsm",
                    from,
                    error = %message,
                    "transitioning assistant to error state"
                );
                let next = AssistantState::Error { message };
                self.current = next.clone();

                TransitionOutcome {
                    changed: true,
                    state: next.clone(),
                    effects: vec![StateEffect::EmitState(next)],
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fsm_wake_from_sleeping_transitions_to_listening() {
        let mut fsm = StateMachine::new();
        assert_eq!(fsm.current(), AssistantState::Sleeping);

        let outcome = fsm.apply(FsmEvent::Wake {
            source: ActivationSource::WakeWord,
            greeting: "Hey, Sir, how are you doing?".to_string(),
            already_listening_reply: Some("I am here with you, Sir.".to_string()),
        });

        assert!(outcome.changed);
        assert_eq!(
            outcome.state,
            AssistantState::Listening {
                source: ActivationSource::WakeWord,
                greeting: "Hey, Sir, how are you doing?".to_string(),
            }
        );
        assert!(outcome.effects.contains(&StateEffect::ShowCompanionOnly));
        assert!(outcome
            .effects
            .contains(&StateEffect::SpeakGreeting("Hey, Sir, how are you doing?".to_string())));
    }

    #[test]
    fn fsm_stop_from_any_active_state_returns_to_sleeping() {
        let active_states = vec![
            AssistantState::Listening {
                source: ActivationSource::PushToTalk,
                greeting: "Hey, Hady, how are you doing?".to_string(),
            },
            AssistantState::Thinking {
                note: Some("Thinking...".to_string()),
            },
            AssistantState::Idea {
                message: "Found it!".to_string(),
            },
            AssistantState::NoIdea {
                reason: "Cannot find app".to_string(),
            },
            AssistantState::Speaking {
                text: "Hey, Hady, how are you doing?".to_string(),
            },
            AssistantState::Error {
                message: "Mic unplugged".to_string(),
            },
        ];

        for state in active_states {
            let mut fsm = StateMachine::new();
            fsm.apply(FsmEvent::Preview(state));
            let stopped = fsm.apply(FsmEvent::Stop);

            assert!(stopped.changed);
            assert_eq!(stopped.state, AssistantState::Sleeping);
            assert!(stopped.effects.contains(&StateEffect::StopAudio));
            assert!(stopped.effects.contains(&StateEffect::HideCompanion));
            assert!(stopped
                .effects
                .contains(&StateEffect::EmitState(AssistantState::Sleeping)));
        }
    }

    #[test]
    fn fsm_re_wake_while_listening_acknowledges_user() {
        let mut fsm = StateMachine::new();
        fsm.apply(FsmEvent::Wake {
            source: ActivationSource::WakeWord,
            greeting: "Hey, Hady, how are you doing?".to_string(),
            already_listening_reply: Some("I am here with you, Hady.".to_string()),
        });

        let repeat = fsm.apply(FsmEvent::Wake {
            source: ActivationSource::WakeWord,
            greeting: "Hey, Hady, how are you doing?".to_string(),
            already_listening_reply: Some("I am here with you, Hady.".to_string()),
        });

        assert!(repeat.changed);
        assert_eq!(
            repeat.state,
            AssistantState::Listening {
                source: ActivationSource::WakeWord,
                greeting: "I am here with you, Hady.".to_string(),
            }
        );
        assert!(repeat
            .effects
            .contains(&StateEffect::SpeakGreeting("I am here with you, Hady.".to_string())));
    }

    #[test]
    fn fsm_ignores_duplicate_wake_while_speaking() {
        let mut fsm = StateMachine::new();
        fsm.apply(FsmEvent::Wake {
            source: ActivationSource::WakeWord,
            greeting: "Hey, Sir, how are you doing?".to_string(),
            already_listening_reply: Some("I am here with you, Sir.".to_string()),
        });
        fsm.apply(FsmEvent::SpeechStarted {
            text: "Hey, Sir, how are you doing?".to_string(),
        });

        let duplicate = fsm.apply(FsmEvent::Wake {
            source: ActivationSource::WakeWord,
            greeting: "Hey, Sir, how are you doing?".to_string(),
            already_listening_reply: Some("I am here with you, Sir.".to_string()),
        });

        assert!(!duplicate.changed);
        assert!(duplicate.effects.is_empty());
        assert!(matches!(fsm.current(), AssistantState::Speaking { .. }));
    }

    #[test]
    fn fsm_wake_recovers_from_error_state_immediately() {
        let mut fsm = StateMachine::new();
        fsm.apply(FsmEvent::Fault("Provider timeout".to_string()));
        assert!(matches!(fsm.current(), AssistantState::Error { .. }));

        let recovered = fsm.apply(FsmEvent::Wake {
            source: ActivationSource::WakeWord,
            greeting: "Hey, Sir, how are you doing?".to_string(),
            already_listening_reply: Some("I am here with you, Sir.".to_string()),
        });
        assert!(recovered.changed);
        assert!(matches!(recovered.state, AssistantState::Listening { .. }));
        assert!(recovered
            .effects
            .contains(&StateEffect::SpeakGreeting("Hey, Sir, how are you doing?".to_string())));
    }

    #[test]
    fn fsm_fault_does_not_auto_spawn_floating_hud() {
        let mut fsm = StateMachine::new();
        let fault = fsm.apply(FsmEvent::Fault("Socket drop".to_string()));
        assert!(matches!(fault.state, AssistantState::Error { .. }));
        assert!(!fault.effects.contains(&StateEffect::ShowCompanionOnly));
        assert!(fault
            .effects
            .contains(&StateEffect::EmitState(AssistantState::Error {
                message: "Socket drop".to_string(),
            })));
    }

    #[test]
    fn fsm_speaking_lifecycle_returns_to_listening_or_sleeping() {
        let mut fsm = StateMachine::new();
        fsm.apply(FsmEvent::Wake {
            source: ActivationSource::PushToTalk,
            greeting: "Hey, Hady, how are you doing?".to_string(),
            already_listening_reply: Some("I am here with you, Hady.".to_string()),
        });

        let speaking = fsm.apply(FsmEvent::SpeechStarted {
            text: "Hey, Hady, how are you doing?".to_string(),
        });
        assert_eq!(
            speaking.state,
            AssistantState::Speaking {
                text: "Hey, Hady, how are you doing?".to_string()
            }
        );

        let finished = fsm.apply(FsmEvent::SpeechFinished {
            dismiss_to_sleep: false,
        });
        assert_eq!(
            finished.state,
            AssistantState::Listening {
                source: ActivationSource::PushToTalk,
                greeting: "Hey, Hady, how are you doing?".to_string()
            }
        );
    }
}
