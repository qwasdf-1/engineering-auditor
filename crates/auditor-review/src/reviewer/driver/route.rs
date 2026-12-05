//! The route a review's questions go over: requests to providers (the
//! direct route), or sessions on an agent runtime (the agent route).

use super::agent::{AgentCaller, AgentRoute, AgentRuntime};
use super::calls::{Caller, QuestionSpend};
use super::progress::Progress;
use super::record::{canonical_digest, EngineeringReview, ReviewCall, Spend};
use super::session::QuestionSession;
use super::{direct, Ending, ReviewSetup};
use crate::{ReviewRoutesV2, StableId, TranscriptRecorder, Transport};

#[derive(Clone, Copy)]
pub enum ReviewRoute<'a> {
    /// The route's providers, called by EA.
    Direct {
        routes: &'a ReviewRoutesV2,
        transport: &'a dyn Transport,
        transcript: &'a TranscriptRecorder,
    },
    /// An agent runtime, one session per question, on EA's tools only.
    Agent {
        route: &'a AgentRoute,
        runtime: &'a dyn AgentRuntime,
    },
}

impl ReviewRoute<'_> {
    /// The digest a review record keeps, so a resume runs on the same
    /// route.
    pub(super) fn digest(&self) -> String {
        match self {
            Self::Direct { routes, .. } => canonical_digest(*routes),
            Self::Agent { route, .. } => canonical_digest(*route),
        }
    }
}

/// The review's caller on its route.
pub(super) enum Route<'a> {
    Direct(Caller<'a>),
    Agent(AgentCaller<'a>),
}

impl<'a> Route<'a> {
    pub(super) fn new(setup: &ReviewSetup<'a>) -> Result<Self, String> {
        match setup.route {
            ReviewRoute::Direct {
                routes,
                transport,
                transcript,
            } => Caller::new(routes, setup.consent, transport, transcript, setup.progress)
                .map(Self::Direct),
            ReviewRoute::Agent { .. } if !setup.consent.allow_hosted => Err("a review sends repository evidence to the agent runtime's model; it needs explicit hosted-review consent".to_string()),
            ReviewRoute::Agent { route, runtime } => {
                AgentCaller::new(route, runtime, setup.progress).map(Self::Agent)
            }
        }
    }

    pub(super) fn spend(&self) -> Spend {
        match self {
            Self::Direct(caller) => caller.spend,
            Self::Agent(caller) => caller.spend,
        }
    }

    pub(super) fn calls(&self) -> &[ReviewCall] {
        match self {
            Self::Direct(caller) => &caller.calls,
            Self::Agent(caller) => &caller.calls,
        }
    }

    pub(super) fn progress(&mut self) -> &mut Progress<'a> {
        match self {
            Self::Direct(caller) => &mut caller.progress,
            Self::Agent(caller) => &mut caller.progress,
        }
    }

    /// Holds requests for the `questions` closing questions still to come;
    /// an agent route's budgets are per question, so it holds none.
    pub(super) fn hold_for_closing(&mut self, questions: usize) {
        if let Self::Direct(caller) = self {
            caller.hold_for_closing(questions);
        }
    }

    pub(super) fn resume(&mut self, prior: &EngineeringReview) {
        match self {
            Self::Direct(caller) => caller.resume(prior),
            Self::Agent(caller) => caller.resume(prior),
        }
    }

    pub(super) fn question_spend(&self, question_id: &StableId) -> QuestionSpend {
        match self {
            Self::Direct(caller) => caller.question_spend(question_id),
            Self::Agent(caller) => caller.question_spend(question_id),
        }
    }

    pub(super) fn converse(&mut self, session: &mut QuestionSession<'_, '_, '_, '_, '_>) -> Ending {
        match self {
            Self::Direct(caller) => direct::converse(session, caller),
            Self::Agent(caller) => caller.converse(session),
        }
    }
}
