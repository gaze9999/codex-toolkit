# Component authoring and maintenance

Read when adding or changing an owned Skill, executable helper, Plugin, MCP adapter or governance layer. Ordinary implementation does not require this workflow.

## Choose the maintained unit

| Need | Owner and format |
|---|---|
| Stable cross-project preference or authorization boundary | Concise global guidance |
| Verified architecture, local convention or required check | Nearest project `AGENTS.md` |
| Repeatable agent decisions, task intake and acceptance | Focused `SKILL.md` |
| Conditional schema, procedure, examples or troubleshooting | Linked `references/` with an explicit loading condition |
| Template or input copied into an output | `assets/`, read only when needed |
| Repeated deterministic processing or reliable external-tool operation | Executable helper, not prose pretending to perform the operation |
| Independently useful processing for both people and agents | Versioned core and CLI in the owning repository. Use its supported runtime and native package manifest. |
| Related installable workflows sharing dependencies or update needs | Plugin, generated from canonical Skills/resources |
| Native structured discovery, guarded client access, resources or notifications | Thin MCP adapter around the same core when the client needs that capability |
| Selection and distribution of Plugins | Marketplace catalog, not an additional executable core |

Prefer an existing compatible command, API or supported Plugin reference. A one-off command or ordinary semantic judgment does not automatically need a Python package. Keep a Skill-specific helper local until independent use or repeated callers justify a shared API. Do not move working code merely to match this table.

## Keep one source and usable boundaries

When recurring feedback spans layers, keep business/API decisions and local acceptance gaps with the project owner, cross-project behavior in Global, framework/API examples in the owning Skill, packaging/install differences with the Plugin owner, and schema/client/authentication/data-boundary issues with the MCP/tool owner. Merge the correction into its existing record and link the responsible source; do not copy one project defect into every layer or invent a component failure without evidence.

- Public portable source belongs in `codex-toolkit`; private `codex-setup` owns personal configuration and machine installation choices. Inspect the actual migration state before changing an owner. Do not require a private checkout or client-cache absolute path at runtime.
- Keep independently runnable cores free of Codex configuration, accounts and MCP imports. CLI and MCP call the same versioned API; preserve existing package identities and compatible callers. Give the adapter its own authentication, allowed roots, limits and structured errors.
- Use supported references first. Self-contained distribution may generate a mirror with source version/revision, file hashes and redistribution authority. Regenerate it from the owner; never edit a generated Skill copy independently or enable duplicate direct/Plugin sources.
- Keep executable dependencies in the owning package/setup requirements. Declare supported Python/OS/architecture and verify actual support. Do not bundle credentials, local state, downloaded runtimes or optional dependencies into every Plugin.
- Standalone Python tools may include `pyproject.toml`/requirements, README, CLI help, examples and focused `docs/` or `references/` for API/data formats and troubleshooting. Keep dependency declarations authoritative in their actual owner, distinguish required/optional or platform-specific extras, and link detailed information instead of copying it into every Skill. Do not create empty directories or require a Skill for ordinary CLI use.
- Secrets stay outside source and artifacts. Preserve third-party licenses and attribution. Reading a private dependency does not authorize redistribution.

## Naming and explanatory comments

When maintaining a requested coding preference, prefer owned Symbol names of 1-3 meaningful English words, following project casing. Preserve clarity, public APIs, framework conventions, external names and identifiers outside scope; avoid opaque abbreviations and unrelated bulk renaming. Longer names remain appropriate for clear meaning or compatibility.

Add explanatory comments inside a method only when multiple decisions, variables, return paths or state interactions need explanation beyond names and structure. Explain the reason or interaction directly, without defensive wording, disclaimers or narration of obvious code. Preserve required license/tool directives and existing material outside scope. Model size alone does not require new JSDoc.

## Language and context budget

Write rules as actionable conditions, responsibilities and acceptance criteria. Remove boilerplate disclaimers and self-justification. Keep runtime gaps in the existing project record; durable instructions retain only the condition and required response. Include a restriction where it changes an operation, preserving authorization and data boundaries.

Write AI-facing guides, briefs, indexes and handoffs in concise English. Human-facing authored Chinese uses concise Taiwan Traditional Chinese and Taiwan wording, never Simplified characters. Use the selected punctuation profile, otherwise preserve the document's style or use normal conventions for new prose. Preserve requested languages, source quotations, contractual copy, code, URLs and versions. These defaults apply even when Global is unavailable. A source is not AI-facing merely because an agent consults it; retain original human/source material and link the relevant sections.

Size follows the loaded decision scope, without local word-count targets. Inspect actual UTF-8 bytes/tokens when discovery or context limits matter. A shorter file does not itself prove better reliability, usage or speed.

| Loaded material | Keep at this layer |
|---|---|
| Skill description | Purpose and discriminating trigger within current standard/parser limits |
| `SKILL.md` body | Essential authority, inputs, decisions and acceptance; route conditional detail |
| Conditional reference | A real use case, with navigation when needed |
| Project instructions or role delta | Durable local facts/constraints absent from inherited layers |
| Global/general instructions | Stable cross-project preferences and boundaries, merging inherited duplicates |

The Agent Skills standard recommends an entrypoint below 500 lines and 5000 tokens. Treat these as upper guidance, not targets or evidence that every line was read. Keep trigger, authorization, essential inputs, stop conditions and acceptance easy to find. Link conditional references directly from the entrypoint; do not default-load all references. Before changing an established large Skill, inspect its callers and unique decisions, not just length.

Codex instruction discovery has a configurable combined byte cap, 32 KiB by default. Check the actual applicable chain and configured limit, including inherited instructions. Keep common rules short and conditional details outside that chain; do not raise the cap automatically or claim a character count equals tokens.

The initial Skill catalog and the combined AGENTS instruction chain have separate budgets. Check the actual host/version, discovery warnings and loaded paths before changing enabled Skills or storage locations. Moving body details to references does not shorten catalog metadata. Plugin membership, installed Skill count and Skills activated for one task are different quantities.

## Reuse collected maintenance evidence

Choose evidence for the current maintenance decision and project. When duplicate data or repeated lookup is a concern, optionally consult the approved lookup/research record through existing configuration or guidance. Read only matching topics, versions, conclusions, original evidence and unresolved conflicts. Direct source checks need no ledger preflight; use [project-specific lookup conditions](shared-workflow.md#optional-lookup-records-and-project-context) when reusing a record.

Compare collected findings with current implementation and confirmed user/project decisions. Refresh necessary primary sources when evidence is missing, stale, incompatible or conflicting, or the request requires verification. If the record is unavailable, report the affected evidence gap and continue independent work from adequate authorized sources. Do not wait for the next scheduled run, create another collector or infer that a collection ran from a Page's modification date.

Pure wording corrections and previously verified mechanical synchronization may reuse compatible evidence. Recheck when meaning, behavior, source provenance or the target state changes. Collection is evidence, not installation/publication authority; preserve private and company data boundaries. For locating and maintaining the selected record, see [shared workflow](shared-workflow.md).

## Add or revise safely

1. Identify the requested outcome, actual users/callers, existing capability, source owner, authorization, inputs/outputs and acceptance. Check current files, metadata and concurrent differences, and apply the collected-evidence conditions above; add only a missing capability or demonstrated correction.
2. Select the narrowest maintained unit above. Keep discovery descriptions discriminating; supply an explicit loading condition for a new reference. Instructions should change decisions, not repeat general model knowledge or project rules.
3. For executable work, preserve explicit inputs, bounded output/errors/exit codes, dry-run or preview when useful, overwrite/hash guards and cleanup of owned resources. Windows/macOS paths and platform differences belong in the relevant implementation/setup, not hardcoded personal paths in portable guidance.
4. When the public API, distribution payload or behavior changes, update its actual version and callers according to the package's compatibility/release policy. Skill, Plugin, core and release versions are distinct. Never equate a metadata bump or working-tree snapshot with a release.
5. Start with readback, metadata, references and relevant syntax. Changed behavior needs targeted fixtures/tests or a real bounded operation. Check CLI help/JSON/exit behavior and core-to-adapter compatibility when affected. Cross-platform source checks do not prove native execution.
6. For a changed Skill, examine an explicit request, a realistic implicit request and an adjacent negative case when useful. Record design/manual review separately from actual model execution. Expand checks only for remaining concrete risk or required release gates.
7. Synchronize only affected, already-authorized installed owners and teaching references. Preview/recheck conflicts, preserve backups and compare content/hash after apply. Use native Plugin management; preserve unrelated settings, disabled states and installations.
8. Report changed files and actual source, package/build, installation, authentication, client discovery/reload and successful-use results separately. Include necessary failures, unverified scope and next action. Do not publish, install a new group or contact an external service just because a reference mentions it.

## Evidence behind this design

- [OpenAI Skills](https://learn.chatgpt.com/docs/build-skills): focused descriptions, instruction-first design and conditional resources; the initial discovery list and a selected Skill body have different budgets
- [OpenAI AGENTS.md](https://learn.chatgpt.com/docs/agent-configuration/agents-md): discovery hierarchy and configurable combined byte limit
- [OpenAI Plugin packaging](https://developers.openai.com/plugins/build/plugins): portable payloads and Git/local marketplace sources
- [Agent Skills specification](https://agentskills.io/specification): metadata limits, scripts/references/assets and progressive disclosure
- [Anthropic engineering case](https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills): executable helpers and task-dependent disclosure
- [Community reading observations](https://www.reddit.com/r/codex/comments/1t1rbqt/codex_may_only_read_the_first_220_lines_of_a/): reported partial reads in particular sessions; this is an anecdotal failure mode, not an official 220-line cap or a cross-model benchmark

Sources checked 2026-10-07. Numeric drafting ranges above are local maintenance choices. Recheck current documentation when host discovery, metadata/schema or executable integration changes.

## Current workflow evidence

Sources checked 2026-10-10. Apply the method to the detected model/client and task; keep optional examples out of the always-loaded instruction chain.

| Source and evidence type | Maintenance decision |
|---|---|
| [OpenAI's Astra guidance](https://developers.openai.com/blog/rethinking-skills-and-prompts-for-gpt-6-astra), model-specific official guidance | Keep descriptions precise and references conditional. Evaluate model-specific recipe changes against actual target runtimes. |
| [OpenAI Skill evals](https://developers.openai.com/blog/eval-skills), official method | Add relevant explicit, implicit and negative cases. Inspect observed actions/results when evaluating behavior; fixture validation remains source validation. |
| [Phelan164/codex-howto](https://github.com/Phelan164/codex-howto), maintained workflow and small controlled seed comparisons | Compare minimal guidance with the existing workflow by task class, acceptance and total run cost. Keep published benchmark effects tied to their tested tasks/models. |
| [Durdinss's workflow](https://www.reddit.com/r/codex/comments/1u9b6xh/whats_your_agentic_ai_setup/), individual Power User report | Route to relevant project material. Select environmental checks by concrete dependencies; retain established task continuation and authorization rules. |
| [QA evidence discussion](https://www.reddit.com/r/codex/comments/1vamjmf/how_do_yall_build_qa_agents_that_actually_work/), individual reports and replies | Prefer runner-produced provenance/results and actual UI/data observations. Keep private artifacts local and use a compact reference when existing output is sufficient. |
| [OpenAI's current Skill documentation](https://learn.chatgpt.com/docs/build-skills), official support | Front-load discriminating triggers for catalog truncation. Check discovery paths and invocation behavior in the selected host; reusable distribution can use a Plugin. |
| [Codex issue #17111](https://github.com/openai/codex/issues/17111), report with maintainer resolution | Separate Skill storage from global AGENTS discovery. The maintainer identified the reported global AGENTS location as unsupported; the issue was closed, not a confirmed current loading defect. |

## Evaluate instruction utility

Use these findings when an instruction/Skill change needs effectiveness evaluation. Original methods and limitations were read on 2026-10-10.

| Original study and version | Applicable method and evidence boundary |
|---|---|
| [Evaluating AGENTS.md, v3, 2026-09-29](https://arxiv.org/html/2602.11988v3), preprint | Compared generated/developer context on Python SWE-bench/CTXbench with selected older models. No generally demonstrated task-resolution gain, and length alone did not explain results. Security and other non-resolution requirements were outside the evaluated outcomes. |
| [SkillsBench, v4, 2026-06-14](https://arxiv.org/html/2602.12670v4), preprint and maintained benchmark | Paired curated-Skill/no-Skill terminal-container tasks across model/harness configurations. Gains vary, with some task regressions. Compact task-specific guidance is a hypothesis to test; task module counts do not define an installed-Skill or Plugin quota. |
| [SWE-Skills-Bench, v1, 2026-03-16](https://arxiv.org/html/2603.15401v1), preliminary preprint | Single Claude Code/Haiku 4.5 configuration with requirement-derived tests highlights compatibility/overhead risks. Sections 3.2 and 4.1 disagree on Skill placement, and the linked code entry returned 404 during this review; loading/reproduction needs verification before reusing its effects. |
| [Skill Coverage, v2, 2026-07-04](https://arxiv.org/html/2606.20659v2), preprint | Maps source-grounded conditional behaviors to observable trajectories, separating uncovered, satisfied and violated cases. Its LLM labels were human-audited but remain fallible; task success and behavior coverage are separate measurements. |

- First identify the actual failure or missing decision. Remove inherited duplicates and irrelevant recipes within scope, while preserving authorization, data and required acceptance boundaries. Neither file length nor benchmark averages justify deleting a needed rule.
- Compare matched representative tasks with the existing and candidate guidance, keeping mandatory instructions in both variants. A no-optional-Skill variant may help attribution. Record model/client, source bytes, discovery/loading, relevant environment, acceptance and total cost/time, including retries and corrections. Do not run paid or external evaluations without the required authorization/data scope.
- Check the selected workflow's applicable behaviors from actual actions/artifacts. Keep loading/reading, constraint applicability, satisfaction/violation and final task acceptance separate. A condition never exercised stays untested; an applicable condition with inadequate evidence remains unknown.
- Validate generated tests against original requirements and representative failures. Deterministic execution establishes the verifier's result, not that the verifier covers every requested outcome. Pair rendered UI, real data and safety/authorization checks with their required evidence.
- Adopt improvements by task class and runtime compatibility. Preserve unfavorable results, compare repeated runs when uncertainty matters and restore the prior guidance if the candidate loses required behavior. Do not transfer a preprint's gain, fixed module count or older-model setting to another runtime.

## Version and publication decisions

Follow the component's established version scheme and current official platform rules. SemVer describes public compatibility, not a release schedule: breaking interfaces require major, compatible features minor, compatible fixes patch; define an explicit policy for pre-1.0 stability. Keep the component name, version, author and repository in its native metadata. Where the CLI or MCP reports a version, read it from that source. For a runtime migration, update build requirements, invocation and index links, then compare the generated package with its source. Skill, Plugin, core and aggregate release versions are independent. Do not bump every component for unrelated CI or documentation changes.

Keep publication authorization separate from version edits, preparation and installation. Use the actual user/project definitions of delivery shorthand. A commit/push request does not authorize a Tag or Release. Apply release delivery only through the actual project's policy; documentation-only repositories may publish through a branch instead. Community examples inform cadence and communication, not mandatory release branches or automatic publication. Use an available packaging-acceptance workflow's conditional Tag guidance for version checkpoints or authorized Tag delivery.

For an authorized release, inspect relevant README/version/license/package metadata, notes, required checks and artifact inputs. Route distribution validation to packaging-acceptance and legal changes to license-maintainer when needed. Optional SECURITY, CONTRIBUTING, CODE_OF_CONDUCT, templates, citation and changelog files depend on audience and maintenance needs; GitHub's community checklist is not a universal Release gate. Preserve verified legal notices and material operating limitations. Recheck platform documentation before changing release automation or settings.


For suspected secret exposure or maintenance of cleanup guidance, read [sensitive-data removal](sensitive-data-removal.md). Keep incident execution separately authorized; normal component maintenance does not authorize history rewrites.


Resolve permitted delivery stages before choosing commands: commit/push, exact-version Tag and GitHub/package release are separate. Patch fixes may need immediate distribution; minor-only milestone tagging is a project option, not a SemVer mandate. Prefer full X.Y.Z tags, keep their commit fixed, and apply project pre-1.0 restrictions without converting them into global policy.
