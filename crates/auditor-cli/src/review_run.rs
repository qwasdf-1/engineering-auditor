//! `review run --experimental-reviewer`: the rebuilt engineering review
//! over a scan's report and repository map, behind an explicit flag until
//! a route qualifies on it (v1.6 plan, Phase B).
//!
//! With `--output`, the record (and the transcript, with `--transcript`)
//! is written after each question, marked stopped until the review ends,
//! so `--resume` with that record continues an interrupted or stopped run.
//! Progress (each question, each retry, each slow request) goes to stderr.
//!
//! `--replay-from <record> --only <kind>` (repeatable) asks only the named
//! kinds of question of a finished review again, on the same subjects with
//! a full run's budget shares, to measure a prompt or template change.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use auditor_detectors::{
    AnalysisMethod, AnalysisRequest, NoGraphProvider, ScanProfile, ScanScope,
    SourceDiscoveryOptions,
};
use auditor_report::parse_repository_map_reference;
use auditor_review::{
    load_and_validate_repository_map, load_history_digest, run_engineering_review, AgentRoute,
    AgentRuntime, AgentRuntimeKind, ClaudeCodeRuntime, EngineeringReview, HostedConsent,
    HttpTransport, OpencodeRuntime, QuestionKind, QuestionTemplateBundle, RecommendationChecker,
    Replay, RepositoryView, ReviewBrief, ReviewPromptBundleV2, ReviewRoute, ReviewRoutesV2,
    ReviewSetup, TranscriptRecorder, VibeRuntime, DEFAULT_PATCH_CHECKS, VIBE_LOGIN,
};
use auditor_scan::{PatchChecker, TestCommand};
use serde_json::Value;

use crate::review_command::{apply_consent, consume_arguments, parse_file, publish};

pub(crate) const PROMPT_BUNDLE: &str =
    include_str!("../../../config/auditor/review-prompt-bundle-v2.json");

#[derive(Default)]
struct Options {
    experimental: bool,
    report: Option<PathBuf>,
    repo_root: Option<PathBuf>,
    routes: Option<PathBuf>,
    agent_route: Option<PathBuf>,
    agent_executable: Option<PathBuf>,
    brief: Option<PathBuf>,
    history: Option<PathBuf>,
    check_patches: bool,
    max_patch_checks: Option<usize>,
    include_references: bool,
    transcript: Option<PathBuf>,
    output: Option<PathBuf>,
    resume: Option<PathBuf>,
    replay_from: Option<PathBuf>,
    only: Vec<QuestionKind>,
    consent: HostedConsent,
}

pub(crate) fn run(args: &[String]) -> Result<String, String> {
    let mut options = Options::default();
    consume_arguments(args, |argument, cursor| {
        if apply_consent(argument, &mut options.consent) {
            return Ok(());
        }
        let mut path = || cursor.required(argument).map(PathBuf::from);
        match argument {
            "--experimental-reviewer" => options.experimental = true,
            "--report" => options.report = Some(path()?),
            "--repo-root" => options.repo_root = Some(path()?),
            "--routes" => options.routes = Some(path()?),
            "--agent-route" => options.agent_route = Some(path()?),
            "--agent-executable" => options.agent_executable = Some(path()?),
            "--brief" => options.brief = Some(path()?),
            "--history" => options.history = Some(path()?),
            "--transcript" => options.transcript = Some(path()?),
            "--output" => options.output = Some(path()?),
            "--resume" => options.resume = Some(path()?),
            "--replay-from" => options.replay_from = Some(path()?),
            "--only" => {
                let value = cursor.required(argument)?;
                options.only.push(
                    serde_json::from_value(Value::String(value.to_string()))
                        .map_err(|_| format!("--only takes a question kind, not `{value}`"))?,
                );
            }
            "--check-patches" => options.check_patches = true,
            "--include-references" => options.include_references = true,
            "--max-patch-checks" => {
                let value = cursor.required(argument)?;
                options.max_patch_checks = Some(
                    value
                        .parse()
                        .map_err(|_| format!("--max-patch-checks takes a count, not `{value}`"))?,
                );
            }
            other => return Err(format!("unknown review run argument `{other}`")),
        }
        Ok(())
    })?;
    if !options.experimental {
        return Err("review run was removed while the engineering review is rebuilt; the rebuilt review runs with --experimental-reviewer (see docs/reference/layer6-llm-review.md)".to_string());
    }
    if options.replay_from.is_some() == options.only.is_empty() {
        return Err("--replay-from and --only go together".to_string());
    }
    review(options)
}

fn review(options: Options) -> Result<String, String> {
    let report_path = options
        .report
        .clone()
        .ok_or("review run requires --report")?;
    let routes = Routes::load(&options)?;
    let repo_root = options.repo_root.unwrap_or_else(|| PathBuf::from("."));
    let brief = options
        .brief
        .map(|path| parse_file(&path, "review brief", ReviewBrief::parse))
        .transpose()?;
    let text = std::fs::read_to_string(&report_path)
        .map_err(|error| format!("failed to read report {}: {error}", report_path.display()))?;
    let reference = parse_repository_map_reference(&text)?;
    let map = load_and_validate_repository_map(&report_path, &repo_root, &reference)
        .map_err(|error| error.to_string())?;
    let report: Value =
        serde_json::from_str(&text).map_err(|error| format!("invalid report: {error}"))?;
    let history = options
        .history
        .map(|path| load_history_digest(&path, &repo_root))
        .transpose()?;
    let mut view = RepositoryView::new(&report, &map)?;
    if let Some(history) = &history {
        view = view.with_history(history);
    }
    let templates = QuestionTemplateBundle::checked_in()?;
    let prompts = ReviewPromptBundleV2::parse(PROMPT_BUNDLE)?;
    let artifacts = [
        Some(report_path.clone()),
        reference
            .path
            .as_ref()
            .and_then(|path| Some(report_path.parent()?.join(path))),
        options.output.clone(),
        options.transcript.clone(),
        routes.sessions().cloned(),
    ];
    let checker = if options.check_patches {
        let tests = brief
            .as_ref()
            .and_then(|brief| brief.test_command.clone())
            .map(|command| TestCommand {
                argv: command.argv,
                timeout: Duration::from_secs(command.timeout_seconds),
                pass_env: command.pass_env,
            });
        let analysis = AnalysisRequest {
            discovery: SourceDiscoveryOptions {
                include_references: options.include_references,
                method: AnalysisMethod::Auto,
            },
            profile: ScanProfile::parse(report["profile"].as_str().unwrap_or("full"))?,
            scope: ScanScope::All,
            repository_map_output: None,
            excluded_paths: artifacts.into_iter().flatten().collect::<BTreeSet<_>>(),
            history_root: None,
        };
        Some(ScanChecker(
            PatchChecker::new(&repo_root, analysis, &NoGraphProvider, tests)?
                .with_complexity_grouping(report.get("finding_grouping").is_some()),
        ))
    } else {
        None
    };
    let prior = options
        .resume
        .map(|path| read_review(&path, "review to resume"))
        .transpose()?;
    let replayed = options
        .replay_from
        .map(|path| read_review(&path, "review to replay"))
        .transpose()?;
    let replay = replayed.as_ref().map(|review| Replay {
        review,
        kinds: options.only.clone(),
    });
    // A resumed run's transcript continues the stopped run's.
    let earlier_transcript = match (&prior, &options.transcript) {
        (Some(_), Some(path)) if path.exists() => {
            let recorded: Value =
                parse_file(path, "transcript", |text| serde_json::from_str(text))?;
            recorded["transcript"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let transport = HttpTransport::default();
    let transcript = if options.transcript.is_some() {
        TranscriptRecorder::enabled()
    } else {
        TranscriptRecorder::null()
    };
    let write_transcript = || -> Result<(), String> {
        let Some(path) = &options.transcript else {
            return Ok(());
        };
        let mut recorded = transcript.to_json(None);
        if let Some(events) = recorded["transcript"].as_array_mut() {
            events.splice(0..0, earlier_transcript.iter().cloned());
        }
        publish(Some(path.clone()), &recorded).map(drop)
    };
    let checkpoint = |review: &EngineeringReview| {
        let written = publish(options.output.clone(), review).and_then(|_| write_transcript());
        if let Err(error) = written {
            eprintln!("auditor: the review checkpoint was not written: {error}");
        }
    };
    let started = Instant::now();
    let label = options
        .output
        .as_ref()
        .map_or_else(|| "review".to_string(), |path| path.display().to_string());
    let progress = |line: &str| {
        let seconds = started.elapsed().as_secs();
        eprintln!(
            "auditor: {label} [{}m{:02}s] {line}",
            seconds / 60,
            seconds % 60
        );
    };
    let review = run_engineering_review(
        &view,
        ReviewSetup {
            repo_root: &repo_root,
            brief: brief.as_ref(),
            templates: &templates,
            prompts: &prompts,
            route: routes.route(&transport, &transcript),
            consent: options.consent,
            checker: checker
                .as_ref()
                .map(|checker| checker as &dyn RecommendationChecker),
            max_patch_checks: options.max_patch_checks.unwrap_or(DEFAULT_PATCH_CHECKS),
            resume: prior.as_ref(),
            replay: replay.as_ref(),
            checkpoint: options
                .output
                .is_some()
                .then_some(&checkpoint as &dyn Fn(&EngineeringReview)),
            progress: Some(&progress),
        },
    )?;
    write_transcript()?;
    let published = publish(options.output, &review)?;
    match &review.stopped {
        Some(reason) if review.answered().next().is_none() => {
            Err(format!("the review answered no question: {reason}"))
        }
        _ => Ok(published),
    }
}

/// The review's route, as the operator gave it.
enum Routes {
    Direct(ReviewRoutesV2),
    /// The route, the runtime that runs its sessions, and their
    /// directory.
    Agent(AgentRoute, Box<dyn AgentRuntime>, PathBuf),
}

impl Routes {
    fn load(options: &Options) -> Result<Self, String> {
        Ok(match (&options.routes, &options.agent_route) {
            (Some(path), None) => {
                Self::Direct(parse_file(path, "provider routes", ReviewRoutesV2::parse)?)
            }
            (None, Some(path)) => {
                let route = parse_file(path, "agent route", AgentRoute::parse)?;
                // Each session's files go beside the record, or in a
                // temporary directory without one.
                let work_dir = options.output.as_ref().map_or_else(
                    || std::env::temp_dir().join(format!("auditor-agent-{}", std::process::id())),
                    |output| PathBuf::from(format!("{}.sessions", output.display())),
                );
                let executable = |default: &str| {
                    options
                        .agent_executable
                        .clone()
                        .unwrap_or_else(|| PathBuf::from(default))
                };
                let runtime: Box<dyn AgentRuntime> = match route.runtime {
                    AgentRuntimeKind::ClaudeCode => Box::new(ClaudeCodeRuntime {
                        executable: executable("claude"),
                        work_dir: work_dir.clone(),
                    }),
                    AgentRuntimeKind::Opencode => Box::new(OpencodeRuntime {
                        executable: executable("opencode"),
                        work_dir: work_dir.clone(),
                    }),
                    AgentRuntimeKind::Vibe => Box::new(VibeRuntime {
                        executable: executable("vibe"),
                        work_dir: work_dir.clone(),
                        login: std::env::var_os(VIBE_LOGIN),
                    }),
                };
                Self::Agent(route, runtime, work_dir)
            }
            _ => return Err("review run requires --routes or --agent-route, not both".to_string()),
        })
    }

    /// The agent sessions' directory, which patch checks leave out.
    fn sessions(&self) -> Option<&PathBuf> {
        match self {
            Self::Direct(_) => None,
            Self::Agent(_, _, work_dir) => Some(work_dir),
        }
    }

    fn route<'a>(
        &'a self,
        transport: &'a HttpTransport,
        transcript: &'a TranscriptRecorder,
    ) -> ReviewRoute<'a> {
        match self {
            Self::Direct(routes) => ReviewRoute::Direct {
                routes,
                transport,
                transcript,
            },
            Self::Agent(route, runtime, _) => ReviewRoute::Agent {
                route,
                runtime: runtime.as_ref(),
            },
        }
    }
}

/// The scan-backed patch checker behind the review's `check_patch`.
struct ScanChecker<'p>(PatchChecker<'p>);

impl RecommendationChecker for ScanChecker<'_> {
    fn check(&self, patch: &str, cited_findings: &[String]) -> Value {
        serde_json::to_value(self.0.check(patch, cited_findings)).expect("a patch check serializes")
    }
}

fn read_review(path: &std::path::Path, what: &str) -> Result<EngineeringReview, String> {
    parse_file(path, what, |text| {
        serde_json::from_str::<EngineeringReview>(text)
            .map_err(|error| format!("invalid {what}: {error}"))
    })
}
