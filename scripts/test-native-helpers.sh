#!/usr/bin/env bash
set -euo pipefail

owned=""
trap '[ -z "$owned" ] || rm -rf "$owned"' EXIT
stop() {
  local child
  for child in $(pgrep -P $$ || true); do kill -TERM -- "-$child" 2>/dev/null || kill -TERM "$child" 2>/dev/null || true; done
  exit "$1"
}
# bash skips the EXIT trap when a signal ends it, as a timeout or a closed session does.
trap 'stop 129' HUP
trap 'stop 130' INT
trap 'stop 143' TERM

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
if [ -n "${1:-}" ]; then
  OUT="$1"
else
  # Private to this run; one assignment creates and records it, so a signal cannot fall between the two.
  owned="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/agenthail-native-helpers.XXXXXX")"
  OUT="$owned"
fi
JOBS="${AGENTHAIL_TEST_JOBS:-$(sysctl -n hw.ncpu)}"

SOURCES=(
  AgenthailAPI.swift
  ExtensionsAPI.swift
  ExtensionModels.swift
  ExtensionEntries.swift
  ExtensionWeb.swift
  ProjectWork.swift
  SentFiles.swift
  TransientNotice.swift
  ClaudeCompactModels.swift
  AgentRoles.swift
  AgentRolesStore.swift
  KeptDelivery.swift
  InboxMessage.swift
  Decisions.swift
  WorkReview.swift
  PeerEnvelope.swift
  TaggedResponses.swift
  AgenthailModel.swift
  AgenthailModelPaging.swift
  AgenthailModelMoves.swift
  AgenthailModelPairing.swift
  AgenthailModelBroadcast.swift
  ScopeTreeCache.swift
  AgenthailModels.swift
  HeldWorkLine.swift
  ComposerAttachment.swift
  ComposerStore.swift
  PendingSend.swift
  SendQueue.swift
  ComposerTextSync.swift
  ComposerCompletion.swift
  DuplicateApplicationPolicy.swift
  EventRetryBackoff.swift
  ObservationWait.swift
  ObservedScope.swift
  SessionCells.swift
  MinuteClock.swift
  MenuSessions.swift
  ConnectionGrace.swift
  RefreshOrder.swift
  CatalogBatch.swift
  CatalogInbox.swift
  CatalogFeed.swift
  HolderPins.swift
  OperationsRefreshPolicy.swift
  RequestAnswer.swift
  RequestAnswerFailure.swift
  SessionEndTurn.swift
  QuestionPager.swift
  QuestionPagerDrafts.swift
  QuestionPagerView.swift
  QuestionPagerParts.swift
  ChipFlow.swift
  RequestCard.swift
  DecisionBasis.swift
  DecisionBasisView.swift
  RequestNotifications.swift
  SessionSelection.swift
  ProjectActions.swift
  SessionAccount.swift
  ProjectTiles.swift
  TileOrderStore.swift
  AccentContrast.swift
  ProjectContents.swift
  ProjectWorktrees.swift
  ProjectNow.swift
  ScopePages.swift
  ScopeReader.swift
  Coalescer.swift
  SessionDisplayKind.swift
  SessionNames.swift
  SessionDetailState.swift
  SnapshotParts.swift
  ViewOrder.swift
  SessionTreeOrder.swift
  SessionAttention.swift
  OrderHold.swift
  DaemonOrder.swift
  CatalogNews.swift
  LeadReplacement.swift
  SessionRowTime.swift
  HostNames.swift
  ClaudeRootLabels.swift
  SessionTree.swift
  PathNames.swift
  SessionListLayout.swift
  MetadataOverlay.swift
  ClaudeSubagentList.swift
  SessionStore.swift
  StatusRefreshPolicy.swift
  SnapshotRefreshPolicy.swift
  ToolPresentation.swift
  TextDiff.swift
  ToolDiffCache.swift
  DiffPresentation.swift
  ToolRunSummary.swift
  TranscriptRows.swift
  TranscriptScrim.swift
  TranscriptScrimMask.swift
  TranscriptScrimRowLayers.swift
  TranscriptScrimRows.swift
  TranscriptTail.swift
  PastedText.swift
  TranscriptRowID.swift
  TranscriptFocus.swift
  LeadCrew.swift
  LedgerReady.swift
  AgentMessage.swift
  TranscriptLinks.swift
  ClampedText.swift
  TurnClock.swift
  TimelineMetadata.swift
  TimelineEventLabel.swift
  TurnNoticePreference.swift
  LaunchSettings.swift
  SessionTurnSettings.swift
  PersonMessageNote.swift
  QueueSteer.swift
  UIConfig.swift
  SurfaceMode.swift
  PaletteTokens.swift
  TextColors.swift
  RoleStyle.swift
  VoiceAPI.swift
  VoiceAudioBridge.swift
  VoiceCallDiagnostics.swift
  VoiceOperatorModel.swift
  macOS/AccentContrastAppKit.swift
  RelativeAge.swift
  RelayFacts.swift
  macOS/DesktopStyle.swift
  macOS/AppearanceDraft.swift
  macOS/AgenthailLink.swift
  macOS/AgenthailProcess.swift
  macOS/AuditFacts.swift
  macOS/DesktopPalette.swift
  macOS/SelectionMark.swift
  macOS/InterfaceStore.swift
  Backdrop.swift
  BackdropLayers.swift
  macOS/BoundedDock.swift
  UsageMeterText.swift
  UsageAccounts.swift
  UsageProxies.swift
  ProxyPrefer.swift
  macOS/ContextRingGauge.swift
  macOS/CatalogPosition.swift
  macOS/ComposerKeys.swift
  macOS/ComposerNSTextView.swift
  macOS/PlainTextInput.swift
  macOS/ComposerTextView.swift
  macOS/PasteToken.swift
  macOS/ComposerPaste.swift
  macOS/ContextBreakdown.swift
  macOS/LocalSend.swift
  macOS/ComposerStatusLine.swift
  macOS/Outbox.swift
  macOS/DraftArchive.swift
  macOS/MainWindowShow.swift
  macOS/Overview.swift
  macOS/QueueFacts.swift
  ScrimField.swift
  GlassSolve.swift
  macOS/DesktopGlass.swift
  macOS/SessionFacts.swift
  macOS/SessionRowNote.swift
  macOS/BackgroundTaskLines.swift
  SessionHandle.swift
  macOS/SessionLaunch.swift
  macOS/OutputSchemaInput.swift
  macOS/TurnOptionsChip.swift
  macOS/GoalFacts.swift
  macOS/ClaudeRunFacts.swift
  SessionOperationControllers.swift
  SessionOperations.swift
  SessionMoves.swift
  FinishedSessions.swift
  macOS/NewSessionDraft.swift
  macOS/NewSessionLabels.swift
  macOS/ClaudeCompact.swift
  macOS/ClaudeCompactDraft.swift
  macOS/ClaudeCompactStore.swift
  macOS/LocalSocketHTTP.swift
  macOS/MacAgentRolesTransport.swift
  macOS/PairingProgress.swift
  macOS/ProjectHeaderFacts.swift
  ProjectBroadcast.swift
  ProjectBrief.swift
  macOS/SessionPane.swift
  macOS/KeptTranscripts.swift
  macOS/MacDecisions.swift
  macOS/PaneScope.swift
  DecisionFeed.swift
  InboxStops.swift
  macOS/DecisionInboxPane.swift
  macOS/ReviewBatchCard.swift
  macOS/ParkedReply.swift
  macOS/TextEditingProbe.swift
  macOS/MacInboxStops.swift
  macOS/InboxStopCard.swift
  macOS/SidebarRow.swift
  macOS/SidebarSectionInputs.swift
  macOS/TileGrid.swift
  macOS/StatusItemsState.swift
  macOS/StatusItems.swift
  macOS/ReadableButtonStyle.swift
  macOS/SessionRefinementMenu.swift
  macOS/SessionSidebarHeader.swift
  macOS/SessionTabs.swift
  macOS/UsageFocus.swift
  macOS/InspectorSettingText.swift
  macOS/ShortcutStore.swift
  macOS/SharedAppShortcuts.swift
  macOS/SlashCommand.swift
  macOS/SpotlightIndex.swift
  macOS/SpotlightCatalog.swift
  macOS/StatusStripFit.swift
  macOS/TranscriptBlock.swift
  macOS/TurnSettingConfirmation.swift
  macOS/TranscriptAgentBlocks.swift
  TranscriptEnd.swift
  macOS/TranscriptClip.swift
  macOS/TranscriptEndCheck.swift
  macOS/TranscriptFollow.swift
  macOS/TranscriptFollowing.swift
  macOS/TranscriptRowTops.swift
  macOS/TranscriptRowHold.swift
  macOS/TranscriptRowAnchor.swift
  macOS/TranscriptSelectionHold.swift
  macOS/TranscriptFeed.swift
  macOS/RevealedRow.swift
  macOS/TranscriptSlots.swift
  macOS/TranscriptRowAction.swift
  macOS/TranscriptTrace.swift
  macOS/VoiceController.swift
  macOS/AncestorFrames.swift
  macOS/BackdropLayerView.swift
  macOS/BackdropSurface.swift
  macOS/FloatingGlass.swift
  macOS/GlassPane.swift
  macOS/SolidContentPane.swift
  macOS/PaneFrame.swift
  macOS/GlassColumnMask.swift
  macOS/ScrimAnchor.swift
  macOS/ScrimMask.swift
  macOS/ScrimRegion.swift
  macOS/ScrimRows.swift
  macOS/ScrimRowsOrigin.swift
  macOS/ScrimText.swift
  macOS/ScrollScrim.swift
  macOS/SplitDividerHider.swift
  macOS/WindowBackdrop.swift
  macOS/WindowBackdropHost.swift
  macOS/WindowRectReader.swift
  macOS/WindowButtons.swift
  macOS/WindowButtonBand.swift
  macOS/FullScreenFit.swift
  macOS/WorkingSpinner.swift
  macOS/StatusIndicator.swift
  macOS/FocusSwitch.swift
  macOS/ConversationHeader.swift
  tests/support/PaneChanges.swift
  tests/support/Signal.swift
  tests/support/SharedShortcuts.swift
)

# Helper tests run on a person's Mac: a window ordered on screen appears on their display.
shown=0
grep -nE '[oO]rderFront|[oO]rderBack|orderWindow|orderedIndex[[:space:]]*=[^=]|setIsVisible|showWindow|runModal|beginSheet|beginCriticalSheet|beginWithCompletionHandler|NSSavePanel|NSOpenPanel' "$ROOT"/native/tests/*_test.swift || shown=$?
if [ "$shown" -eq 0 ]; then
  echo "helper tests lay out windows without putting them on screen"
  exit 1
elif [ "$shown" -ne 1 ]; then
  echo "could not scan the helper tests for windows put on screen"
  exit 1
fi

[ -n "$owned" ] || rm -rf "$OUT"
mkdir -p "$OUT/logs"
swiftc -parse-as-library -emit-library -static -enable-testing \
  -module-name AgenthailHelpers \
  -emit-module -emit-module-path "$OUT/AgenthailHelpers.swiftmodule" \
  -o "$OUT/libAgenthailHelpers.a" \
  "${SOURCES[@]/#/$ROOT/native/}" 2>"$OUT/logs/AgenthailHelpers.log" || {
  cat "$OUT/logs/AgenthailHelpers.log"
  exit 1
}

run_test() {
  local test="$1" name
  name="$(basename "$test" .swift)"
  # Actor data-race checks trap when main-actor code runs off the main actor,
  # so a race in a test fails every run instead of crashing now and then.
  if swiftc -parse-as-library -Xfrontend -enable-actor-data-race-checks -I "$OUT" -L "$OUT" -lAgenthailHelpers "$test" -o "$OUT/$name" >"$OUT/logs/$name.log" 2>&1 &&
    "$OUT/$name" >>"$OUT/logs/$name.log" 2>&1; then
    echo "ok   $name"
  else
    echo "FAIL $name"
    sed 's/^/     /' "$OUT/logs/$name.log"
    return 1
  fi
}
export -f run_test
export OUT

# In the background and in its own process group, so a signal is handled at once and stops every worker.
set -m
xargs -0 -n1 -P "$JOBS" bash -c 'run_test "$1"' _ < <(printf '%s\0' "$ROOT"/native/tests/*_test.swift) &
set +m
wait $!
