# Rustgram visual audit — second-pass proposal

## Status

Design approval pending. This document is an execution proposal, not a claim that the second pass has been implemented. The checkpoint archive contains the first-pass three-theme implementation.

## Scope and invariants

Improve all existing UI surfaces, not add unrelated Telegram features. Preserve the Rust core, UniFFI contracts, account data, native navigation, and existing messaging actions. Keep iOS 16 as the minimum deployment target. Preserve the supplied source ZIP unchanged. Do not package signing keys, build outputs, or newly collected credentials.

## Approaches for approval

1. **Polish the existing three themes (recommended).** Keep Liquidmorph, Material 3 and Dot; complete their visual language, responsive layouts, accessibility and state coverage across every existing screen. Lowest disruption to existing flows.
2. **One flagship theme.** Focus on a single Liquidmorph-inspired design and defer the other themes. Greater visual consistency, but changes the previous three-theme direction.
3. **Navigation and screen redesign.** Rework information hierarchy and major screen composition as well as styling. Larger behavioral and verification scope; requires separate navigation approval.

## Evidence from the current source

- Shared palettes, backgrounds, unread badges and press feedback already exist in `ios/Rustgram/RustgramAppearance.swift`.
- Settings already offers persistent three-theme selection and miniature previews.
- Chat and conversation empty states exist; do not replace them blindly.
- Chat navigation currently labels non-channel/non-forum conversations as “в сети” without checking an actual presence value. Audit this misleading state before presenting presence as real.
- Conversation reactions use a horizontal stack; test overflow with many reactions and maximum text size.
- Message bubbles reserve a fixed 40-point opposing gutter; test narrow phones and accessibility text sizes.
- Reply and pinned previews truncate to one line; assess larger-text alternatives without making the composer unmanageably tall.
- Chat avatars use a separate rainbow palette. Check whether it weakens Dot’s intended monochrome identity, and verify initials contrast independently of accent contrast.
- Glass currently uses an existing material-based fallback. Do not describe it as a verified native Liquid Glass implementation.

## Execution sequence after approval

### 1. Capture a reproducible baseline

- Inventory every authored Swift screen, reusable view, modal, toolbar and destructive action.
- Record existing functionality and each screen’s loading, empty, error, disabled, populated and long-content states. Mark unsupported states explicitly rather than inventing backend information.
- Add repeatable static checks for project source membership, minimum deployment target, appearance persistence/fallback and preservation of core files.
- Capture native baseline screenshots when a Mac, Apple SDK, TDLib libraries and test iPhone are available.

### 2. Complete the shared visual system

- Audit semantic text, accent, disabled, separator, incoming/outgoing and destructive colors in both light and dark mode.
- Check composited surfaces and avatar initials, not only solid accent pairs.
- Define consistent spacing, corners, row density, title hierarchy and control geometry using existing components before creating new ones.
- Verify Reduce Transparency, Reduce Motion and Increase Contrast independently.
- Preserve native focus, gestures and platform behavior; avoid ornamental animation on scroll or message arrival.

### 3. Refine core journeys

- Chats/archive/topics: hierarchy, badges, long names, search states, pagination affordances and empty states.
- Conversation: readable bubbles and metadata, reply/edit/pinned hierarchy, reaction wrapping, narrow-width behavior and history positioning.
- Composer: large-text layout, attachments, multiline input, keyboard avoidance, disabled/sending feedback and descriptive controls.
- Never show fabricated presence or success feedback unsupported by model state.

### 4. Refine all auxiliary surfaces

- Authorization/recovery/missing credentials: keyboard layout, readable instructions, progress/errors and primary action hierarchy.
- Settings/theme previews/profile/chat profile/contacts/gifts: shared surfaces, selection semantics, long content and modal dismissal consistency.
- Review every icon-only action for an accessible name and usable touch target.
- Preserve existing language and labels unless a specific clarity problem is identified.

### 5. Verification gates

- For each behavior change: reproduce with a focused test first, implement minimally, then rerun the relevant checks.
- Run source-level checks on Windows, clearly labeling them as static checks rather than Swift type checking.
- On a properly provisioned Mac: compile the device target, run the Rust tests, then execute existing navigation and messaging flows on a test account.
- Device matrix: all three themes × light/dark; narrow iPhone and iPad layouts; default and largest accessibility text; VoiceOver; Reduce Motion; Reduce Transparency; Increase Contrast.
- Cover text/photo/video/file sending, history pagination, search, reply/edit, forum topics, theme persistence, authorization, archive and profile navigation.
- Capture chat list, conversation, settings and authorization screenshots for each theme; compare before/after at matching device size.
- Do not mark release-ready until native compilation and runtime checks pass.

### 6. Delivery

- Save intermediate source checkpoints in `C:\Users\kyu0tud3\Downloads` before risky or lengthy work.
- Deliver a uniquely named source ZIP containing the project, this plan, verification evidence and explicit unresolved items.
- Verify the archive can be opened, contains the expected source and plan, and record its SHA-256.
- The deliverable is source code, not a compiled IPA, unless native build/signing prerequisites are supplied and verified.

## Tooling and current limits

The current Windows session exposes PowerShell archive tooling. The initial command lookup found no Swift, Cargo, Python or xcodebuild executable. No additional software has been installed. Installing arbitrary tools is not useful unless they unlock a specific verification step. Windows tool installation alone does not provide an Apple iOS runtime or validate the SwiftUI UI. Native libraries under `ios/Rustgram/Libraries` were reported absent in the first-pass audit and must be provisioned before native build verification.

## Completion record

- [x] Read the existing plan and key shared/settings/chat implementations.
- [x] Draft approaches, concrete audit targets and execution gates.
- [x] User approves an approach and this design scope (approach 1: polish the existing three themes).
- [x] Complete screen inventory and reproducible baseline checks.
- [x] Implement second-pass improvements with focused tests — see `logs/release-1.3.0-b1.md` §6:
      real presence from `userStatus*` (no fabricated states), reaction wrapping
      (`ReactionFlowLayout`), adaptive opposing gutter (12 pt at accessibility sizes),
      monochrome Dot avatars, VoiceOver labels for reactions/picker/chat header.
- [x] Run static verification and record results (55 Rust tests green, clippy clean).
- [ ] Run native build and device visual/accessibility checks (requires Apple tooling).
- [x] Deliver final updated source package and verification report (`rustgram-1.3.0-b1.zip`).

Update 2026-12-07: the evidence items that motivated the second pass have been
addressed as follows: fabricated presence replaced by real TDLib presence data;
reactions now wrap instead of overflowing; the fixed 40-point gutter is adaptive;
Dot avatars are monochrome; icon-only actions carry accessible names. Native
device verification remains open.
