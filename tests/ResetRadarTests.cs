using System;
using System.Globalization;
using CodexUsageOverlay;

internal static class ResetRadarTests
{
    private static int failures;

    private static int Main()
    {
        Run("native analytics uses dated official totals and preserves missing days", NativeAnalyticsTests.Verify);
        Run("reset credit expiry uses official dates and sends deduplicated timely reminders", ResetCreditExpiryTests.Verify);
        Run("direct installer rejects unsafe metadata and corrupted downloads", GitHubReleaseUpdateTests.InstallerDownloadIsVerified);
        Run("rate-limited metadata uses verified official release assets", ReleaseInstallerFallbackTests.RateLimitUsesVerifiedOfficialAssets);
        Run("unsafe fallback metadata never reaches installation", ReleaseInstallerFallbackTests.UnsafeFallbackMetadataStopsInstallation);
        Run("non-rate-limit metadata errors do not use fallback", ReleaseInstallerFallbackTests.OtherErrorsDoNotUseFallback);
        Run("download failure reasons are specific and redact private details", ReleaseInstallerFallbackTests.FailureReasonsAreSpecificAndRedacted);
        Run("HTTP failure transport preserves status and rate-limit headers", ReleaseInstallerHttpTests.TransportPreservesHttpFailureCategory);
        Run("updater honors environment proxy and NO_PROXY with real HTTP transport", GitHubRequestProxyTests.Verify);
        Run("temporary updater connections retry without weakening permanent failures", ReleaseInstallerDownloadTests.TemporaryConnectionFailuresAreRetried);
        Run("installer ranges overlap in time and publish verified aggregate progress", ReleaseInstallerDownloadTests.ParallelRangesAreVerifiedAndReported);
        Run("ignored installer ranges fall back without double-counted progress", ReleaseInstallerDownloadTests.IgnoredRangesFallBackWithoutDuplicateProgress);
        Run("invalid installer ranges and bodies never publish ready", ReleaseInstallerDownloadTests.InvalidTransfersNeverPublishReady);
        Run("installer promotion failure preserves the old file and never completes", ReleaseInstallerDownloadTests.FilePromotionFailureDoesNotComplete);
        Run("production installer HTTP transport sends real concurrent ranges", ReleaseInstallerHttpTests.ProductionTransportSendsConcurrentRanges);
        Run("Codex context signal stays local and respects freshness", CodexContextSignalTests.Verify);
        Run("first-token average uses official samples with incremental bounded reads", CodexTurnTimingTests.Verify);
        Run("status and context reuse bounded incremental rollout reads", CodexRolloutTailReaderTests.Verify);
        Run("session cache eviction preserves current rollout segments and incremental reads", MemoryCacheTests.Verify);
        Run("package cleanup respects ownership, changed files, opt-in and deferred installation", PackageCleanupTests.Verify);
        Run("context monitoring follows the last hour of activity including continuations", MemoryCacheTests.RecentActivity);
        Run("native-memory recovery waits for sustained pressure, idle input and cooldown", OverlayMemoryRecoveryTests.Verify);
        Run("completed reset is today", CompletedResetIsToday);
        Run("completed reset hides the status dot", CompletedResetHidesStatusDot);
        Run("future schedule today is pending", FutureScheduleTodayIsPending);
        Run("expired exact schedule is not today", ExpiredExactScheduleIsNotToday);
        Run("date-precision schedule remains active for its full day", DatePrecisionScheduleUsesFullDayWindow);
        Run("published multi-day schedule retains its explicit window", PublishedScheduleWindow);
        Run("scheduled date range crosses Shanghai local day", DateRangeCrossesShanghaiLocalDay);
        Run("Pacific date range honors daylight saving transition", DateRangeHonorsDaylightSavingTransition);
        Run("exactly thirty hours is still fresh", ExactlyThirtyHoursIsFresh);
        Run("over thirty hours is offline", OverThirtyHoursIsOffline);
        Run("future feed timestamp is rejected", FutureFeedTimestampIsRejected);
        Run("bare local timestamp is rejected", BareTimestampIsRejected);
        Run("wrong source host is rejected", WrongSourceHostIsRejected);
        Run("operator source event is accepted", OperatorSourceEventIsAccepted);
        Run("operator schedule rationale is accepted", OperatorScheduleRationaleIsAccepted);
        Run("reset bank completion rationale is accepted", ResetBankCompletionRationaleIsAccepted);
        Run("context inferred schedule rationale is accepted", ContextInferredScheduleRationaleIsAccepted);
        Run("unknown schedule rationale is rejected", UnknownScheduleRationaleIsRejected);
        Run("banked preview stays distinct from global reset", BankedPreviewIsDistinct);
        Run("unknown event does not disable known events", UnknownEventIsIsolated);
        Run("banked preview without reset type is inferred", BankedPreviewWithoutType);
        Run("conflicting reset type is not displayed", ConflictingResetType);
        Run("same-time schedule selection ignores feed order", ScheduleOrderIsStable);
        Run("confidence and countdown are displayed", ConfidenceAndCountdownAreDisplayed);
        Run("completed banner expires at local midnight", CompletedBannerExpiresAtLocalMidnight);
        Run("cached radar is not shown as live", CachedRadarIsNotShownAsLive);
        Run("transient network failure preserves fresh radar", TransientNetworkFailurePreservesFreshRadar);
        Run("stale network failure becomes offline", StaleNetworkFailureBecomesOffline);
        Run("scheduled headline uses reset time", ScheduledHeadlineUsesResetTime);
        Run("completed reset overrides active schedule", CompletedResetOverridesActiveSchedule);
        Run("completed schedule stays cleared after local midnight", CompletedScheduleStaysClearedAfterLocalMidnight);
        Run("layered bitmap uses logical DPI", RenderingCompatibilityTests.LayeredBitmapUsesLogicalDpi);
        Run("panel hierarchy has readable primary, secondary, selected and link states", RenderingCompatibilityTests.PanelHierarchyUsesReadableStates);
        Run("unsafe font falls back to text font", RenderingCompatibilityTests.UnsafeFontFallsBackToTextFont);
        Run("all UI text uses Microsoft YaHei", RenderingCompatibilityTests.AllUiTextUsesMicrosoftYaHei);
        Run("text renders at mixed DPI scale", RenderingCompatibilityTests.TextRendersAtMixedDpiScale);
        Run("radar banner ink uses true vertical center", RenderingCompatibilityTests.BannerInkUsesTrueVerticalCenter);
        Run("radar banner balances mixed scripts", RenderingCompatibilityTests.MixedScriptsUseOpticalTextRuns);
        Run("gear accent follows the active theme", RenderingCompatibilityTests.GearAccentFollowsTheme);
        Run("capsule surface stays consistent across themes", RenderingCompatibilityTests.CapsuleSurfaceStaysConsistentAcrossThemes);
        Run("composer inside text stays readable on light input", RenderingCompatibilityTests.ComposerInsideInkRemainsReadableOnLightSurface);
        Run("text-only ink stays readable on light title bar", RenderingCompatibilityTests.TextOnlyInkRemainsReadableOnLightSurface);
        Run("composer inside rainbow ink stays distinct and readable", RenderingCompatibilityTests.ComposerInsideRainbowInkIsDistinctAndReadable);
        Run("plan label uses optical vertical center", RenderingCompatibilityTests.PlanLabelUsesOpticalVerticalCenter);
        Run("update menu uses readable rainbow palette", UpdateMenuVisualsTests.UpdateMenuUsesReadableRainbowPalette);
        Run("rainbow menu separates update and exit actions", UpdateMenuVisualsTests.RainbowMenuSeparatesUpdateAndExitActions);
        Run("update menu follows the selected theme", UpdateMenuVisualsTests.UpdateMenuPaletteFollowsSelectedTheme);
        Run("main usage does not own mouse input", OverlayInteractionTests.MainUsageIsNotInteractive);
        Run("radar status click opens Runway", OverlayInteractionTests.RadarStatusClickOpensRunway);
        Run("right click gear shows update menu", OverlayInteractionTests.RightClickGearShowsUpdateMenu);
        Run("update menu reflects release state", OverlayInteractionTests.UpdateMenuReflectsReleaseState);
        Run("bottom capsule detects only a conversation composer", OverlayInteractionTests.ConversationComposerDetectionIgnoresSettingsFields);
        Run("bottom capsule follows the composer after resize", OverlayInteractionTests.BottomOverlayFollowsComposerCenter);
        Run("composer below reserves the input footer", OverlayInteractionTests.ComposerBelowReservesInputFooter);
        Run("composer inside stays in the toolbar safe zone", OverlayInteractionTests.ComposerInsideUsesToolbarSafeZone);
        Run("composer inside keeps a settings gear", OverlayInteractionTests.ComposerInsideKeepsASettingsGearWithoutCoveringUsage);
        Run("one-line capsules use a centered group", OverlayInteractionTests.OneLineCapsulesUseACenteredGroupAndTrueVerticalCenter);
        Run("title-bar width keeps all usage fields visible", OverlayInteractionTests.TitleBarWidthKeepsAllUsageFieldsVisible);
        Run("refresh and gear use symmetric paired controls", OverlayInteractionTests.RefreshAndGearUseSymmetricPairedControls);
        Run("all utility controls have immediate hit areas", OverlayInteractionTests.AllUtilityControlsHaveImmediateHitAreas);
        Run("two-line capsules fit their text", OverlayInteractionTests.TwoLineCapsulesFitTheirTextInsteadOfTheWholeRail);
        Run("overlay follows the host window drag immediately", OverlayInteractionTests.OverlayFollowsTheHostMoveWithoutWaitingForALayoutPass);
        Run("expanded composer panel keeps the header in place", OverlayInteractionTests.ExpandedPanelKeepsBottomHeaderInPlace);
        Run("radar banner follows the display position", OverlayInteractionTests.ResetRadarBannerFollowsDisplayPosition);
        Run("context nudge and composer strip stay on screen", OverlayInteractionTests.ContextNudgeOpensBelowTitleBar);
        Run("thread context badges match only unique sidebar titles", CodexThreadContextTests.Verify);
        Run("long usage status keeps the Token value visible", UsageDisplayTextTests.LongRateLimitStatusIsLocalizedAndTokenIsKept);
        Run("wide usage layout keeps detailed labels", UsageDisplayTextTests.WideLayoutKeepsDetailedLabels);
        Run("Plus usage layout includes five hour quota", UsageDisplayTextTests.PlusLayoutIncludesFiveHourQuota);
        Run("missing quota windows degrade gracefully", UsageDisplayTextTests.MissingQuotaWindowsDegradeGracefully);
        Run("zero five hour quota is displayed before weekly quota", UsageDisplayTextTests.ZeroShortQuotaIsDisplayedBeforeWeeklyQuota);
        Run("Pro plan shows unlimited five hour quota", UsageDisplayTextTests.ProPlanShowsUnlimitedFiveHourQuota);
        Run("capsule layout keeps field order and value-only Token", UsageDisplayTextTests.CapsuleSectionsKeepFieldOrderAndUseTokenValueOnly);
        Run("composer inside includes the plan label", UsageDisplayTextTests.ComposerInsideCapsulesIncludePlan);
        Run("narrow usage layout prioritizes Token", UsageDisplayTextTests.NarrowLayoutPrioritizesToken);
        Run("account and quota are required for trusted usage", UsageTrustPolicyTests.AccountAndQuotaAreRequiredForTrustedSnapshot);
        Run("ChatGPT nullable email and real Free window are accepted", UsageTrustPolicyTests.ChatgptWithNullEmailAndFreeWindowIsAccepted);
        Run("non-ChatGPT identity is rejected", UsageTrustPolicyTests.NonChatgptIdentityIsRejected);
        Run("Business workspace plan survives empty quota windows", UsageTrustPolicyTests.BusinessWorkspacePlanWithoutWindowsKeepsPlan);
        Run("Codex limit bucket is preferred", UsageTrustPolicyTests.CodexLimitBucketIsPreferred);
        Run("Team nested Codex limit bucket is accepted", UsageTrustPolicyTests.TeamNestedCodexBucketIsAcceptedWithoutLegacyRateLimits);
        Run("quota plan overrides account plan", UsageTrustPolicyTests.QuotaPlanOverridesAccountPlan);
        Run("valid window plan overrides account fallback", UsageTrustPolicyTests.ValidWindowPlanOverridesAccountFallback);
        Run("invalid window plan does not leak", UsageTrustPolicyTests.InvalidWindowPlanDoesNotLeakIntoSnapshot);
        Run("quota window requires duration", UsageTrustPolicyTests.WindowWithoutDurationIsRejected);
        Run("weekly partial response preserves cached fields", UsageTrustPolicyTests.PartialWeeklyWindowPreservesCachedFields);
        Run("explicit zero reset credits override cache", UsageTrustPolicyTests.ExplicitZeroCreditsOverridesCachedCount);
        Run("valid Pro snapshot repairs cached Free", UsageTrustPolicyTests.ValidProSnapshotRepairsCachedFree);
        Run("rejected usage snapshot leaves cache untouched", UsageTrustPolicyTests.RejectedSnapshotLeavesCacheUntouched);
        Run("newer stable GitHub release is detected", GitHubReleaseUpdateTests.NewerStableReleaseIsDetected);
        Run("GitHub prerelease is ignored", GitHubReleaseUpdateTests.PrereleaseIsIgnored);
        Run("foreign GitHub release URL is rejected", GitHubReleaseUpdateTests.ForeignReleaseUrlIsRejected);
        Run("current GitHub release does not prompt", GitHubReleaseUpdateTests.CurrentReleaseDoesNotPrompt);
        Run("GitHub release URL allowlist is strict", GitHubReleaseUpdateTests.ReleaseUrlAllowlistIsStrict);
        Run("manual update check only bypasses time throttle", GitHubReleaseUpdateTests.ManualCheckBypassesOnlyTimeThrottle);
        Run("first-run guide migration preserves existing users", OverlaySettingsTests.FirstRunGuideMigrationPreservesExistingUsers);
        Run("new settings default to the title bar", OverlaySettingsTests.NewSettingsDefaultToTitleBar);
        Run("legacy default title font migrates to twelve", OverlaySettingsTests.LegacyDefaultTitleFontMigratesToTwelve);
        Run("guide bubble follows anchor and stays on screen", OverlaySettingsTests.GuideBubbleFollowsAnchorAndStaysOnScreen);
        Run("completed guide survives an older settings draft", OverlaySettingsTests.CompletedGuideSurvivesAnOlderSettingsDraft);
        Run("independent settings uses monotonic guide state", OverlaySettingsTests.IndependentSettingsUsesMonotonicGuideState);
        Run("legacy two-line layout preference is cleared", OverlaySettingsTests.LegacyTwoLinePreferenceIsRemovedOnSave);
        Run("bottom capsule position setting round-trips", OverlaySettingsTests.BottomCapsulePositionRoundTrips);
        Run("composer below position setting round-trips", OverlaySettingsTests.ComposerBelowPositionRoundTrips);
        Run("bottom capsule style setting round-trips", OverlaySettingsTests.BottomCapsuleStyleRoundTrips);
        Run("composer inside layout setting round-trips", OverlaySettingsTests.ComposerInsideLayoutRoundTrips);
        Run("context monitoring defaults off and preferences round-trip", OverlaySettingsTests.SidebarContextExpandedRoundTrips);
        Run("display-position font sizes round-trip independently", OverlaySettingsTests.DisplayPositionFontSizesRoundTripIndependently);
        Run("MSIX package download defaults to the desktop", MsixUpdaterTests.UsesDesktopForDownloadedPackages);
        Run("MSIX updater targets Codex official package family", MsixUpdaterTests.TargetsTheOfficialCodexPackageFamily);

        Console.WriteLine(failures == 0 ? "All reset radar tests passed." : failures + " reset radar test(s) failed.");
        return failures == 0 ? 0 : 1;
    }

    private static void CompletedResetIsToday()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-07-28T12:30:00Z");
        ResetRadarData data = Parse(Feed(
            "2026-07-28T12:30:00Z",
            "2026-07-28T12:30:00Z",
            CompletedEvent("2026-07-28T12:00:00Z", "1001")), now);
        Assert(data.Status == ResetRadarStatus.CompletedToday, data.Status.ToString());
        Assert(data.SourceUrl.EndsWith("/1001", StringComparison.Ordinal), data.SourceUrl);
    }

    private static void CompletedResetHidesStatusDot()
    {
        ResetRadarData completed = new ResetRadarData
        {
            Status = ResetRadarStatus.CompletedToday
        };
        ResetRadarData scheduled = new ResetRadarData
        {
            Status = ResetRadarStatus.ScheduledToday
        };
        ResetRadarData noSignal = new ResetRadarData
        {
            Status = ResetRadarStatus.NoSignal
        };

        Assert(!ResetRadarDisplay.ShouldShowStatusDot(completed), "completed reset still has a status dot");
        Assert(ResetRadarDisplay.ShouldShowStatusDot(scheduled), "scheduled reset lost its status dot");
        Assert(!ResetRadarDisplay.ShouldShowStatusDot(noSignal), "no-signal reset still has a status dot");
    }

    private static void FutureScheduleTodayIsPending()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-07-28T12:00:00Z");
        ResetRadarData data = Parse(Feed(
            "2026-07-28T12:00:00Z",
            "2026-07-28T12:00:00Z",
            ScheduledEvent("2026-07-28T11:00:00Z", "2026-07-28T13:00:00Z", "1002")), now);
        Assert(data.Status == ResetRadarStatus.ScheduledToday, data.Status.ToString());
    }

    private static void ConfidenceAndCountdownAreDisplayed()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-08-10T02:02:27Z");
        ResetRadarData data = Parse(Feed(
            "2026-08-10T02:02:27Z",
            "2026-08-10T02:02:27Z",
            ScheduledEvent("2026-08-08T20:34:50Z", "2026-08-10T07:00:00Z", "1007")), now);
        Assert(data.Confidence.HasValue && Math.Abs(data.Confidence.Value - 0.95d) < 0.0001d,
            data.Confidence.HasValue ? data.Confidence.Value.ToString() : "missing confidence");
        Assert(ResetRadarDisplay.ConfidenceSuffix(data) == " · 置信度 95%",
            ResetRadarDisplay.ConfidenceSuffix(data));
        CultureInfo culture = CultureInfo.GetCultureInfo("zh-CN");
        string localStart = data.EffectiveAt.Value.ToLocalTime().ToString("M月d日 HH:mm", culture);
        string localEnd = data.EffectiveUntil.Value.ToLocalTime().ToString("M月d日 HH:mm", culture);
        string expected = "计划重置：" + localStart + "—" + localEnd +
            " · 4小时57分33秒后—28小时56分33秒后";
        Assert(ResetRadarDisplay.BuildPrimaryLine(data, now) ==
            expected,
            ResetRadarDisplay.BuildPrimaryLine(data, now));
    }

    private static void CompletedBannerExpiresAtLocalMidnight()
    {
        DateTimeOffset localOccurrence = new DateTimeOffset(
            new DateTime(2026, 8, 10, 23, 59, 30),
            TimeZoneInfo.Local.GetUtcOffset(new DateTime(2026, 8, 10, 23, 59, 30)));
        ResetRadarData data = new ResetRadarData
        {
            Status = ResetRadarStatus.CompletedToday,
            AnnouncedAt = localOccurrence,
            SourceUrl = "https://x.com/thsottiaux/status/1008",
            NetworkAvailable = true
        };
        Assert(ResetRadarDisplay.ShouldShow(data, localOccurrence), "completion hidden before midnight");
        Assert(!ResetRadarDisplay.ShouldShow(data, localOccurrence.AddMinutes(1)),
            "completion remained visible after midnight");
    }

    private static void CachedRadarIsNotShownAsLive()
    {
        ResetRadarData data = new ResetRadarData
        {
            Status = ResetRadarStatus.ScheduledToday,
            EffectiveAt = DateTimeOffset.Now.AddHours(1),
            EffectiveUntil = DateTimeOffset.Now.AddHours(2),
            SourceUrl = "https://x.com/thsottiaux/status/1009",
            NetworkAvailable = false,
            IsFromCache = true
        };
        Assert(!ResetRadarDisplay.ShouldShow(data, DateTimeOffset.Now), "cached event was shown as live");
    }

    private static void TransientNetworkFailurePreservesFreshRadar()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-07-28T12:00:00Z");
        ResetRadarData previous = Parse(Feed(
            "2026-07-28T12:00:00Z",
            "2026-07-28T11:00:00Z",
            ScheduledEvent("2026-07-28T10:00:00Z", "2026-07-28T13:00:00Z", "1014")), now);
        ResetRadarData failed = ResetRadarParser.WithNetworkFailure(previous, "连接超时", now.AddMinutes(1));
        Assert(failed.Status == ResetRadarStatus.ScheduledToday, failed.Status.ToString());
        Assert(failed.StatusLabel == "今日有预告", failed.StatusLabel);
        Assert(failed.RefreshPending, "refresh retry state was not retained");
        Assert(failed.IsFromCache && !failed.NetworkAvailable, "fresh data was not marked as cached retry");
        Assert(ResetRadarDisplay.BuildHeadline(failed, now).EndsWith(" · 网络重试中", StringComparison.Ordinal),
            ResetRadarDisplay.BuildHeadline(failed, now));
    }

    private static void StaleNetworkFailureBecomesOffline()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-07-28T12:00:00Z");
        ResetRadarData previous = Parse(Feed(
            "2026-07-28T12:00:00Z",
            "2026-07-27T05:59:59Z",
            String.Empty), now);
        ResetRadarData failed = ResetRadarParser.WithNetworkFailure(previous, "连接超时", now);
        Assert(failed.Status == ResetRadarStatus.Offline, failed.Status.ToString());
        Assert(!failed.RefreshPending, "stale data remained in retry state");
    }

    private static void ScheduledHeadlineUsesResetTime()
    {
        DateTime localNowValue = new DateTime(2026, 8, 10, 10, 2, 27, DateTimeKind.Unspecified);
        DateTime localStartValue = new DateTime(2026, 8, 10, 15, 0, 0, DateTimeKind.Unspecified);
        DateTimeOffset localNow = new DateTimeOffset(
            localNowValue,
            TimeZoneInfo.Local.GetUtcOffset(localNowValue));
        DateTimeOffset localStart = new DateTimeOffset(
            localStartValue,
            TimeZoneInfo.Local.GetUtcOffset(localStartValue));
        ResetRadarData data = new ResetRadarData
        {
            Status = ResetRadarStatus.ScheduledToday,
            StatusLabel = "今日有预告",
            EffectiveAt = localStart
        };
        Assert(ResetRadarDisplay.BuildHeadline(data, localNow) == "预计今日15:00后有重置",
            ResetRadarDisplay.BuildHeadline(data, localNow));
        Assert(ResetRadarDisplay.BuildPillLabel(data, localNow) == "15:00后重置",
            ResetRadarDisplay.BuildPillLabel(data, localNow));
        data.EffectiveUntil = localStart.AddHours(24);
        data.Confidence = 0.65d;
        DateTimeOffset activeNow = localStart.AddMinutes(1);
        string expectedActive = "65%会重置 · 预计：" +
            localStart.ToLocalTime().ToString("M月d日 HH:mm", CultureInfo.GetCultureInfo("zh-CN")) + "—" +
            data.EffectiveUntil.Value.ToLocalTime().ToString("M月d日 HH:mm", CultureInfo.GetCultureInfo("zh-CN"));
        Assert(ResetRadarDisplay.BuildHeadline(data, activeNow) == expectedActive,
            ResetRadarDisplay.BuildHeadline(data, activeNow));
        Assert(ResetRadarDisplay.BuildPillLabel(data, activeNow) == "65%会重置",
            ResetRadarDisplay.BuildPillLabel(data, activeNow));
    }

    private static void CompletedResetOverridesActiveSchedule()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-08-10T12:00:00Z");
        string events = ScheduledEvent("2026-08-08T20:34:50Z", "2026-08-10T07:00:00Z", "1010") +
            "," + CompletedEvent("2026-08-10T12:00:00Z", "1011");
        ResetRadarData data = Parse(Feed(
            "2026-08-10T12:00:00Z",
            "2026-08-10T12:00:00Z",
            events), now);
        Assert(data.Status == ResetRadarStatus.CompletedToday, data.Status.ToString());
        Assert(data.EvidencePostId == "1011", data.EvidencePostId);
    }

    private static void CompletedScheduleStaysClearedAfterLocalMidnight()
    {
        DateTimeOffset scheduleStart = DateTimeOffset.Parse("2026-08-10T07:00:00Z");
        DateTime localMidnightValue = scheduleStart.ToLocalTime().Date.AddDays(1);
        DateTimeOffset localMidnight = new DateTimeOffset(
            localMidnightValue,
            TimeZoneInfo.Local.GetUtcOffset(localMidnightValue));
        DateTimeOffset completedAt = localMidnight.AddMinutes(-1);
        DateTimeOffset now = localMidnight.AddMinutes(1);
        string events = ScheduledEvent(
            "2026-08-08T20:34:50Z",
            scheduleStart.ToString("o", CultureInfo.InvariantCulture),
            "1012") + "," + CompletedEvent(
                completedAt.ToUniversalTime().ToString("o", CultureInfo.InvariantCulture),
                "1013");
        ResetRadarData data = Parse(Feed(
            now.ToUniversalTime().ToString("o", CultureInfo.InvariantCulture),
            now.ToUniversalTime().ToString("o", CultureInfo.InvariantCulture),
            events), now);
        Assert(data.Status == ResetRadarStatus.NoSignal, data.Status.ToString());
    }

    private static void ExpiredExactScheduleIsNotToday()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-07-28T12:00:00Z");
        ResetRadarData data = Parse(Feed(
            "2026-07-28T12:00:00Z",
            "2026-07-28T12:00:00Z",
            ScheduledEvent("2026-07-28T10:00:00Z", "2026-07-28T11:00:00Z", "1003")), now);
        Assert(data.Status == ResetRadarStatus.NoSignal, data.Status.ToString());
    }

    private static void DatePrecisionScheduleUsesFullDayWindow()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-09-02T06:30:00Z");
        string schedule = "{\"kind\":\"reset_scheduled\",\"announcedAt\":\"2026-09-01T00:12:30Z\",\"effectiveAt\":\"2026-09-01T14:00:00Z\",\"schedulePrecision\":\"date\",\"scope\":{\"plans\":[\"all\"],\"windows\":[\"unknown\"]},\"source\":{\"origin\":\"operator\",\"postId\":\"op_date_window\"},\"confidence\":0.65,\"rationale\":\"Operator-confirmed Codex quota reset schedule without an X announcement.\",\"text\":\"Operator-confirmed reset schedule.\"}";
        ResetRadarData data = Parse(Feed(
            "2026-09-02T06:30:00Z",
            "2026-09-02T06:30:00Z",
            schedule), now);
        Assert(data.Status == ResetRadarStatus.ScheduledToday, data.Status.ToString());
        Assert(data.EffectiveUntil == DateTimeOffset.Parse("2026-09-02T13:59:00Z"),
            data.EffectiveUntil.HasValue ? data.EffectiveUntil.Value.ToString("o") : "missing end");
    }

    private static void PublishedScheduleWindow()
    {
        string schedule = ScheduledEvent("2026-09-26T21:41:35Z", "2026-09-28T07:00:00Z", "2103963215885701493")
            .Replace("\"kind\":", "\"schedulePrecision\":\"date\",\"scheduleWindow\":{\"startAt\":\"2026-09-28T07:00:00Z\",\"endAt\":\"2026-10-05T07:00:00Z\"},\"kind\":");
        ResetRadarData data = Parse(Feed("2026-09-30T08:00:00Z", "2026-09-30T08:00:00Z", schedule),
            DateTimeOffset.Parse("2026-09-30T08:00:00Z"));
        Assert(data.Status == ResetRadarStatus.ScheduledToday &&
            data.EffectiveUntil == DateTimeOffset.Parse("2026-10-05T07:00:00Z").AddTicks(-1),
            "multi-day published window was replaced by an inferred one-day window");
        Assert(ResetRadarService.FeedUrl == "https://didcodexreset.com/api/status.json", "legacy redirecting feed URL remains");
    }

    private static void DateRangeCrossesShanghaiLocalDay()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-08-10T16:00:00Z");
        ResetRadarData data = Parse(Feed(
            "2026-08-10T16:00:00Z",
            "2026-08-10T16:00:00Z",
            ScheduledEvent("2026-08-08T20:34:50Z", "2026-08-10T07:00:00Z", "1004")), now);
        Assert(data.Status == ResetRadarStatus.ScheduledToday, data.Status.ToString());
        Assert(data.EffectiveUntil.HasValue && data.EffectiveUntil.Value == DateTimeOffset.Parse("2026-08-11T06:59:00Z"),
            data.EffectiveUntil.HasValue ? data.EffectiveUntil.Value.ToString("o") : "missing end");
    }

    private static void ExactlyThirtyHoursIsFresh()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-07-28T12:00:00Z");
        ResetRadarData data = Parse(Feed(
            "2026-07-28T12:00:00Z",
            "2026-07-27T06:00:00Z",
            String.Empty), now);
        Assert(data.Status == ResetRadarStatus.NoSignal, data.Status.ToString());
    }

    private static void DateRangeHonorsDaylightSavingTransition()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-03-08T09:00:00Z");
        ResetRadarData data = Parse(Feed(
            "2026-03-08T09:00:00Z",
            "2026-03-08T09:00:00Z",
            ScheduledEvent("2026-03-07T20:00:00Z", "2026-03-08T08:00:00Z", "1006")), now);
        Assert(data.EffectiveUntil.HasValue && data.EffectiveUntil.Value == DateTimeOffset.Parse("2026-03-09T06:59:00Z"),
            data.EffectiveUntil.HasValue ? data.EffectiveUntil.Value.ToString("o") : "missing end");
    }

    private static void OverThirtyHoursIsOffline()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-07-28T12:00:01Z");
        ResetRadarData data = Parse(Feed(
            "2026-07-28T12:00:01Z",
            "2026-07-27T06:00:00Z",
            String.Empty), now);
        Assert(data.Status == ResetRadarStatus.Offline, data.Status.ToString());
    }

    private static void BareTimestampIsRejected()
    {
        ResetRadarData data;
        string error;
        string json = Feed("2026-07-28T12:00:00", "2026-07-28T12:00:00Z", String.Empty);
        bool parsed = ResetRadarParser.TryParse(json, DateTimeOffset.Parse("2026-07-28T12:00:00Z"), out data, out error);
        Assert(!parsed, "unexpectedly parsed");
    }

    private static void FutureFeedTimestampIsRejected()
    {
        ResetRadarData data;
        string error;
        string json = Feed("2026-07-28T12:20:01Z", "2026-07-28T12:00:00Z", String.Empty);
        bool parsed = ResetRadarParser.TryParse(json, DateTimeOffset.Parse("2026-07-28T12:00:00Z"), out data, out error);
        Assert(!parsed, "unexpectedly parsed");
    }

    private static void WrongSourceHostIsRejected()
    {
        ResetRadarData data;
        string error;
        string json = Feed(
            "2026-07-28T12:00:00Z",
            "2026-07-28T12:00:00Z",
            CompletedEvent("2026-07-28T11:00:00Z", "1005")).Replace("https://x.com/", "https://example.com/");
        bool parsed = ResetRadarParser.TryParse(json, DateTimeOffset.Parse("2026-07-28T12:00:00Z"), out data, out error);
        Assert(!parsed, "unexpectedly parsed");
    }

    private static void OperatorSourceEventIsAccepted()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-08-28T01:09:02Z");
        string json = Feed(
            "2026-08-28T01:09:02Z",
            "2026-08-28T01:09:02Z",
            "{\"kind\":\"reset_completed\",\"announcedAt\":\"2026-08-25T14:30:00Z\",\"effectiveAt\":\"2026-08-25T14:30:00Z\",\"scope\":{\"plans\":[\"all\"],\"windows\":[\"unknown\"]},\"source\":{\"origin\":\"operator\",\"postId\":\"op_4c549b7d3147b644968bb73a\"},\"confidence\":1.0,\"rationale\":\"Operator-confirmed Codex quota reset without an X announcement.\",\"text\":\"Operator-confirmed reset.\"}");
        ResetRadarData data;
        string error;
        bool parsed = ResetRadarParser.TryParse(json, now, out data, out error);
        Assert(parsed, error);
        Assert(data.SourceUrl == ResetRadarService.SiteUrl, data.SourceUrl);
    }

    private static void UnknownScheduleRationaleIsRejected()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-08-31T02:00:02Z");
        string json = Feed(
            "2026-08-31T02:00:02Z",
            "2026-08-31T02:00:02Z",
            Event("reset_scheduled", "2026-08-29T21:23:38Z", "2026-08-31T07:00:00Z", "2093811840258293948",
                "Unrecognized reset preview rationale."));
        ResetRadarData data;
        string error;
        bool parsed = ResetRadarParser.TryParse(json, now, out data, out error);
        Assert(parsed && data.NetworkAvailable, error);
        Assert(data.Status == ResetRadarStatus.NoSignal, "unknown signal was trusted");
        Assert(data.LastError.Contains("忽略"), "missing compatibility diagnostic");
    }

    private static void OperatorScheduleRationaleIsAccepted()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-09-01T00:30:00Z");
        string json = Feed(
            "2026-09-01T00:30:00Z",
            "2026-09-01T00:30:00Z",
            "{\"kind\":\"reset_scheduled\",\"announcedAt\":\"2026-09-01T00:12:30Z\",\"effectiveAt\":\"2026-09-01T01:00:00Z\",\"scope\":{\"plans\":[\"all\"],\"windows\":[\"unknown\"]},\"source\":{\"origin\":\"operator\",\"postId\":\"op_77973cda8bc5d0be9afde39e\"},\"confidence\":0.98,\"rationale\":\"Operator-confirmed Codex quota reset schedule without an X announcement.\",\"text\":\"Operator-confirmed reset schedule.\"}");
        ResetRadarData data;
        string error;
        bool parsed = ResetRadarParser.TryParse(json, now, out data, out error);
        Assert(parsed, error);
        Assert(data.Status == ResetRadarStatus.ScheduledToday, data.Status.ToString());
        Assert(data.EventKind == "reset_scheduled", data.EventKind);
        Assert(ResetRadarDisplay.ShouldShow(data, now), "operator schedule did not show the radar banner");
    }

    private static void BankedPreviewIsDistinct()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-09-22T08:00:00Z");
        string bank = Event("reset_scheduled", "2026-09-19T16:48:38Z", "2026-09-22T07:00:00Z", "2101352781219258527",
            "High-probability Codex reset-bank credit preview inferred from context.")
            .Replace("\"kind\":", "\"resetType\":\"banked\",\"schedulePrecision\":\"date\",\"kind\":");
        string global = CompletedEvent("2026-09-22T07:30:00Z", "2101352781219258528");
        ResetRadarData data = Parse(Feed("2026-09-22T08:00:00Z", "2026-09-22T08:00:00Z", bank + "," + global), now);
        Assert(data.Status == ResetRadarStatus.ScheduledToday, "global completion incorrectly cleared banked preview");
        Assert(ResetRadarDisplay.BuildPillLabel(data, now).Contains("重置券"), "banked preview mislabeled as global reset");
        Assert(ResetRadarDisplay.BuildHeadline(data, now).Contains("重置券"), "banked headline missing");
    }

    private static void BankedPreviewWithoutType()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-09-22T08:00:00Z");
        string bank = Event("reset_scheduled", "2026-09-22T07:00:00Z", "2026-09-22T09:00:00Z", "2101352781219258527",
            "High-probability Codex reset-bank credit preview inferred from context.");
        ResetRadarData data = Parse(Feed(now.ToString("o"), now.ToString("o"), bank), now);
        Assert(data.ResetType == "banked", "missing type became global reset");
        Assert(ResetRadarDisplay.BuildPillLabel(data, now).Contains("重置券"), "missing banked label");
    }

    private static void ConflictingResetType()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-09-22T08:00:00Z");
        string bank = Event("reset_scheduled", "2026-09-22T07:00:00Z", "2026-09-22T09:00:00Z", "2101352781219258527",
            "High-probability Codex reset-bank credit preview inferred from context.")
            .Replace("\"kind\":", "\"resetType\":\"global\",\"kind\":");
        ResetRadarData data = Parse(Feed(now.ToString("o"), now.ToString("o"), bank), now);
        Assert(!ResetRadarDisplay.ShouldShow(data, now), "conflicting event advertised a reset");
        Assert(data.LastError.Contains("忽略"), "missing diagnostic");
    }

    private static void ScheduleOrderIsStable()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-09-22T08:00:00Z");
        string older = Event("reset_scheduled", "2026-09-22T06:00:00Z", "2026-09-22T09:00:00Z", "2101352781219258527",
            "Explicit Codex quota reset schedule.");
        string newer = Event("reset_scheduled", "2026-09-22T07:00:00Z", "2026-09-22T09:00:00Z", "2101352781219258528",
            "Explicit Codex quota reset schedule.");
        ResetRadarData first = Parse(Feed(now.ToString("o"), now.ToString("o"), older + "," + newer), now);
        ResetRadarData second = Parse(Feed(now.ToString("o"), now.ToString("o"), newer + "," + older), now);
        Assert(first.EvidencePostId == second.EvidencePostId && first.EvidencePostId == "2101352781219258528", "feed order changed selected announcement");
    }

    private static void UnknownEventIsIsolated()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-09-22T08:00:00Z");
        string unknown = Event("future_kind", "2026-09-22T07:30:00Z", null, "2101352781219258529", "Future event.");
        ResetRadarData data = Parse(Feed("2026-09-22T08:00:00Z", "2026-09-22T08:00:00Z",
            unknown + "," + CompletedEvent("2026-09-22T07:30:00Z", "2101352781219258528")), now);
        Assert(data.NetworkAvailable && data.Status == ResetRadarStatus.CompletedToday, "unknown event disabled radar");
        Assert(data.LastError.Contains("忽略"), "missing ignored-event diagnostic");
    }

    private static void ResetBankCompletionRationaleIsAccepted()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-08-22T01:00:00Z");
        ResetRadarData data = Parse(Feed(
            "2026-08-22T01:00:00Z",
            "2026-08-22T01:00:00Z",
            Event("reset_completed", "2026-08-22T00:50:36Z", null, "1015",
                "Explicit Codex reset-bank credit announcement.")), now);
        Assert(data.Status == ResetRadarStatus.CompletedToday, data.Status.ToString());
    }

    private static void ContextInferredScheduleRationaleIsAccepted()
    {
        DateTimeOffset now = DateTimeOffset.Parse("2026-08-31T02:00:02Z");
        string json = Feed(
            "2026-08-31T02:00:02Z",
            "2026-08-31T02:00:02Z",
            Event("reset_scheduled", "2026-08-29T21:23:38Z", "2026-08-31T07:00:00Z", "2093811840258293947",
                "High-probability Codex quota reset preview inferred from context."));
        ResetRadarData data;
        string error;
        bool parsed = ResetRadarParser.TryParse(json, now, out data, out error);
        Assert(parsed, error);
        Assert(data.Status == ResetRadarStatus.ScheduledToday, data.Status.ToString());
        Assert(data.EventKind == "reset_scheduled", data.EventKind);
        Assert(data.EvidencePostId == "2093811840258293947", data.EvidencePostId);
        Assert(data.EffectiveAt == DateTimeOffset.Parse("2026-08-31T07:00:00Z"),
            data.EffectiveAt.HasValue ? data.EffectiveAt.Value.ToString("o") : "missing effectiveAt");
    }

    private static ResetRadarData Parse(string json, DateTimeOffset now)
    {
        ResetRadarData data;
        string error;
        if (!ResetRadarParser.TryParse(json, now, out data, out error))
            throw new InvalidOperationException(error);
        return data;
    }

    private static string Feed(string generatedAt, string lastSuccessfulCheckAt, string events)
    {
        return "{\"schemaVersion\":1," +
            "\"generatedAt\":\"" + generatedAt + "\"," +
            "\"lastSuccessfulCheckAt\":\"" + lastSuccessfulCheckAt + "\"," +
            "\"monitor\":{\"status\":\"ok\",\"errorCode\":null}," +
            "\"events\":[" + events + "]}";
    }

    private static string CompletedEvent(string announcedAt, string postId)
    {
        return Event("reset_completed", announcedAt, null, postId,
            "Explicit Codex quota reset announcement.");
    }

    private static string ScheduledEvent(string announcedAt, string effectiveAt, string postId)
    {
        return Event("reset_scheduled", announcedAt, effectiveAt, postId,
            "Explicit Codex quota reset schedule.");
    }

    private static string Event(string kind, string announcedAt, string effectiveAt, string postId, string rationale)
    {
        string effective = effectiveAt == null ? "null" : "\"" + effectiveAt + "\"";
        return "{\"kind\":\"" + kind + "\"," +
            "\"announcedAt\":\"" + announcedAt + "\"," +
            "\"effectiveAt\":" + effective + "," +
            "\"scope\":{\"plans\":[\"all\"],\"windows\":[\"weekly\"]}," +
            "\"source\":{\"handle\":\"thsottiaux\",\"postId\":\"" + postId + "\"," +
            "\"url\":\"https://x.com/thsottiaux/status/" + postId + "\"}," +
            "\"confidence\":0.95,\"rationale\":\"" + rationale + "\"," +
            "\"text\":\"Test reset announcement.\"}";
    }

    private static void Run(string name, Action test)
    {
        try
        {
            test();
            Console.WriteLine("PASS " + name);
        }
        catch (Exception ex)
        {
            failures++;
            Console.WriteLine("FAIL " + name + ": " + ex.Message);
        }
    }

    private static void Assert(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }
}
