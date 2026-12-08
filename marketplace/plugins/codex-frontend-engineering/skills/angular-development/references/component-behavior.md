# Angular Component Behavior

- Read actual component/template/form callers. Preserve required/optional inputs, output payloads, selector/host bindings, content projection and public component APIs.
- Detect Reactive Forms, template-driven forms or version-supported Signal Forms. Preserve value normalization, validation, pending/disabled/touched/dirty states, async-validator cancellation and submission/reset behavior. Do not migrate forms merely because a newer API exists.
- Signals represent reactive values, RxJS models streams and timing. Inspect subscription/initial-value/error/completion semantics before converting. Reuse `toSignal` results rather than creating repeated subscriptions, and respect injection-context/destruction ownership.
- Keep derived values computed/pure. An effect is not a replacement for explicit ownership or event commands. Verify real installed API semantics before introducing resource/effect/interop helpers.
- Preserve template tracking identity, focus, field state and accessible errors when changing loops/conditions. Do not use index identity for reorderable entities without checking state consequences.
- Respect OnPush/zoneless/SSR/hydration only when configured. Server rendering must not access browser globals or leak request state. Measure the affected render path before caching/memoization or change-detection redesign.
- In company/client work, map the project-approved wording and trigger to the template literal, conditional branch or service that displays each changed prompt. Check pristine/API hydration, field dirty state, save versus submit, stage-specific validation and correction clearing. Keep red borders and authorized messages aligned; do not infer display timing from validator existence. Preserve invalid/overlength values and applicable action blocks until corrected, with existing visible protection causes. If wording is unspecified, record the gap rather than inventing copy or dropping the validator.
- Use focused checks for the changed contract, with expected success/invalid/async/race/teardown states where meaningful. Real navigation, overlays/focus and host integration require the corresponding runner/browser evidence.

Authoritative starting points, select the matching documentation version: [RxJS interop](https://angular.dev/ecosystem/rxjs-interop), [Angular forms](https://angular.dev/guide/forms), [dependency injection](https://angular.dev/guide/di).

For nested dialogs, identify which dialog owns Escape and how busy state affects
dismissal. When revising a keyboard binding, exercise Escape with focus inside
each dialog and verify where focus lands after closing. Preserve native dialog
semantics when resolving template lint findings.

For a responsive diagram based on an HTML reference, compare positions in the
same container coordinate system. Include reserved label space, sparse data and
overflow. Resize the container with the same data and check node positions,
connector endpoints and the scrollable extent.

## Structural refactor acceptance

When moving members into a base class or extracting services, compare initializer order, injected dependencies, constructor/super timing, lifecycle overrides, reactive subscriptions and state ownership. Text or normalized-member equality supports preservation but cannot prove runtime equivalence. Reuse affected existing checks for the real caller and lifecycle; report unexercised paths. Barrel exports must preserve public imports and avoid internal cycles; fewer imports or lines alone do not justify inheritance or splitting.
