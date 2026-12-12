import SwiftUI

struct ExpandedView: View {
    @ObservedObject var vm: NotchViewModel

    var body: some View {
        let notch = vm.notch.size
        let width = vm.openWidth

        VStack(spacing: 0) {
            HeaderView(vm: vm, battery: vm.battery, shelf: vm.shelf, timer: vm.timer, notifications: vm.notifications,
                       capture: vm.capture, claude: vm.claude)
                .frame(height: notch.height)

            ZStack {
                if vm.isDropTargeted && vm.claudeTakesDrops {
                    DropChooser(target: vm.dropTarget, count: vm.dragItemCount)
                        .transition(.asymmetric(insertion: .islandContent(anchor: .top).animation(.spring(response: 0.36, dampingFraction: 0.8)),
                                                removal: .opacity.animation(.easeOut(duration: 0.14))))
                        .zIndex(1)
                } else {
                switch vm.tab {
                case .home:
                    HomeView(vm: vm)
                        .transition(Self.page(.islandSlide(.leading)))
                case .notifications:
                    NotificationsView(vm: vm, notifications: vm.notifications)
                        .transition(Self.page(.islandSlide(.trailing)))
                case .timer:
                    TimerView(timer: vm.timer)
                        .transition(Self.page(.islandContent(anchor: .center)))
                case .notes:
                    NotesView(vm: vm, store: vm.notes)
                        .transition(Self.page(.islandSlide(.trailing)))
                case .shelf:
                    ShelfView(shelf: vm.shelf, isTargeted: vm.isDropTargeted,
                              askClaude: vm.claudeTakesDrops ? { vm.giveToClaude($0) } : nil)
                        .transition(Self.page(.islandSlide(.trailing)))
                case .capture:
                    CaptureView(vm: vm, capture: vm.capture, shelf: vm.shelf)
                        .transition(Self.page(.islandSlide(.trailing)))
                case .claude:
                    ClaudeView(vm: vm, claude: vm.claude, code: vm.claudeCode)
                        .transition(Self.page(.islandSlide(.trailing)))
                case .controls:
                    ControlsView(vm: vm, volume: vm.volume, brightness: vm.brightness, picker: vm.colorPicker)
                        .transition(Self.page(.islandSlide(.trailing)))
                }
                }
            }
            .padding(.top, 10)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
        .padding(.horizontal, 20)
        .padding(.bottom, 16)
        // Fixed size: the island's frame animates around it and reveals it, without re-layout.
        .frame(width: width, height: notch.height + vm.openContentHeight, alignment: .top)
    }
}

extension ExpandedView {
    /// Tab change: the old page fades out at once, the new one slides in just behind it,
    /// so the two never pile up while the island resizes (e.g. stretching to Notes).
    static func page(_ insertion: AnyTransition) -> AnyTransition {
        .asymmetric(insertion: insertion.animation(.spring(response: 0.38, dampingFraction: 0.86).delay(0.06)),
                    removal: .opacity.animation(.easeOut(duration: 0.1)))
    }
}

// MARK: - Header (lives on both sides of the camera)

private struct HeaderView: View {
    @ObservedObject var vm: NotchViewModel
    @ObservedObject var battery: BatteryService
    @ObservedObject var shelf: ShelfStore
    @ObservedObject var timer: TimerService
    @ObservedObject var notifications: NotificationService
    @ObservedObject var capture: ScreenCaptureService
    @ObservedObject var claude: ClaudeService

    var body: some View {
        let notch = vm.notch.size.width
        // From the island's left edge to the camera's: the tabs are centred in it, with at
        // least `Self.tabMargin` on each side (content is inset by 20 pt, hence the offset).
        let region = (vm.openWidth - notch) / 2
        HStack(spacing: 0) {
            // Ever more compact rather than ever sliding under the camera: the selected
            // tab's title goes first, then the room around each icon.
            ViewThatFits(in: .horizontal) {
                tabs(showTitle: true, padding: 8)
                tabs(showTitle: false, padding: 8)
                tabs(showTitle: false, padding: 6)
                tabs(showTitle: false, padding: 4.5)
                tabs(showTitle: false, padding: 3, spacing: 1)
            }
            .frame(width: max(region - Self.tabMargin * 2, 0))
            .frame(width: region)
            .padding(.leading, -20)
            Spacer(minLength: notch + 12)
            HStack(spacing: 10) {
                if battery.hasBattery {
                    HStack(spacing: 5) {
                        Text("\(battery.level) %")
                            .font(.system(size: 11, weight: .medium).monospacedDigit())
                            .foregroundStyle(.primary.opacity(0.7))
                        BatteryGlyph(level: battery.level, charging: battery.isCharging)
                    }
                    .help(battery.isCharging ? "En charge" : (battery.isPluggedIn ? "Branché" : "Sur batterie"))
                }
                UpdateButton(updater: vm.updater)
                IslandIconButton(symbol: "gearshape.fill", size: 12, frame: 24, help: "Réglages") {
                    vm.close()
                    vm.openSettings?()
                }
            }
        }
        .padding(.top, 2)
    }

    private static let tabMargin: CGFloat = 12

    private func tabs(showTitle: Bool, padding: CGFloat, spacing: CGFloat = 2) -> some View {
        TabSwitcher(tab: $vm.tab, tabs: vm.visibleTabs, shelfCount: shelf.items.count, timerActive: timer.isActive,
                    unread: notifications.unreadCount, recording: capture.isRecording,
                    claude: claude.permission != nil || !vm.claudeCode.pending.isEmpty ? .waiting : (claude.isBusy ? .working : nil),
                    showTitle: showTitle, itemPadding: padding, itemSpacing: spacing)
            .fixedSize()
    }
}

enum ClaudeDot { case working, waiting }

/// On the Claude tab: a slow pulse while Claude works, a stronger one when it waits.
private struct ClaudeTabDot: View {
    var state: ClaudeDot

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30)) { context in
            let t = context.date.timeIntervalSinceReferenceDate
            let pulse = (sin(t * (state == .waiting ? 6 : 3)) + 1) / 2
            Circle()
                .fill(ClaudeView.tint)
                .frame(width: 5, height: 5)
                .opacity(0.45 + 0.55 * pulse)
                .scaleEffect(state == .waiting ? 0.9 + 0.35 * pulse : 1)
        }
        .frame(width: 7, height: 7)
    }
}

private struct TabSwitcher: View {
    @Binding var tab: NotchViewModel.Tab
    var tabs: [NotchViewModel.Tab]
    var shelfCount: Int
    var timerActive: Bool
    var unread: Int
    var recording: Bool
    /// Claude works (or waits for the user) in its tab.
    var claude: ClaudeDot?
    var showTitle: Bool
    var itemPadding: CGFloat = 8
    var itemSpacing: CGFloat = 2
    @Environment(\.colorScheme) private var scheme
    @Environment(\.islandTheme) private var theme
    @Namespace private var selection

    var body: some View {
        HStack(spacing: itemSpacing) {
            ForEach(tabs) { item in
                let selected = tab == item
                Button {
                    // The island stretches to and from the taller Notes page on the opening spring.
                    let stretches = item.isTall != tab.isTall
                    withAnimation(stretches ? .islandOpen : .spring(response: 0.36, dampingFraction: 0.84)) { tab = item }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: item.symbol)
                            .font(.system(size: 10, weight: .bold))
                        if selected && showTitle {
                            Text(item.title)
                                .font(.system(size: 11, weight: .semibold))
                                .fixedSize()
                                .transition(.opacity.combined(with: .scale(scale: 0.8, anchor: .leading)))
                        }
                        if item == .notifications && unread > 0 && !selected {
                            Text("\(min(unread, 99))")
                                .font(.system(size: 9, weight: .bold).monospacedDigit())
                                .foregroundStyle(theme.onAccent)
                                .padding(.horizontal, 4)
                                .frame(minWidth: 14, minHeight: 14)
                                .background(Capsule().fill(theme.uiAccent))
                                .transition(.scale.combined(with: .opacity))
                        }
                        if item == .timer && timerActive && !selected {
                            Circle()
                                .fill(.orange)
                                .frame(width: 5, height: 5)
                                .transition(.scale.combined(with: .opacity))
                        }
                        if item == .claude, let claude, !selected {
                            ClaudeTabDot(state: claude)
                                .transition(.scale.combined(with: .opacity))
                        }
                        if item == .capture && recording && !selected {
                            Circle()
                                .fill(.red)
                                .frame(width: 5, height: 5)
                                .transition(.scale.combined(with: .opacity))
                        }
                        if item == .shelf && shelfCount > 0 && !selected {
                            Text("\(shelfCount)")
                                .font(.system(size: 9, weight: .bold).monospacedDigit())
                                .padding(.horizontal, 4)
                                .frame(minWidth: 14, minHeight: 14)
                                .background(Capsule().fill(.primary.opacity(0.22)))
                                .transition(.scale.combined(with: .opacity))
                        }
                    }
                    .padding(.horizontal, itemPadding)
                    .frame(height: 22)
                    .foregroundStyle(selected ? AnyShapeStyle(scheme == .dark ? Color.black : .white) : AnyShapeStyle(.primary.opacity(0.7)))
                    .background {
                        if selected {
                            Capsule()
                                .fill(.primary)
                                .matchedGeometryEffect(id: "selection", in: selection)
                        }
                    }
                    .contentShape(Capsule())
                }
                .buttonStyle(PressScaleButtonStyle(scale: 0.92))
                .accessibilityLabel(item.title)
            }
        }
        .padding(2)
        .islandGlass(Capsule())
    }
}

// MARK: - Home

private struct HomeView: View {
    @ObservedObject var vm: NotchViewModel

    var body: some View {
        HStack(alignment: .top, spacing: 16) {
            // The player takes ~58 % of the width, whatever the island size.
            MediaPlayerView(media: vm.media, volume: vm.volume, swipe: vm.mediaSwipe, visible: vm.expandedVisible)
                .frame(width: ((vm.openWidth - 40 - 33) * 0.58).rounded())
            Rectangle()
                .fill(.primary.opacity(0.08))
                .frame(width: 1)
                .padding(.vertical, 6)
            CalendarCardView(calendar: vm.calendar, pager: vm.weekPager)
        }
    }
}

/// Header pill shown when a new version is available: one click downloads, verifies and
/// installs it, then Islet relaunches.
private struct UpdateButton: View {
    @ObservedObject var updater: UpdateService
    @Environment(\.islandTheme) private var theme

    var body: some View {
        Group {
            switch updater.state {
            case .available(let release):
                Button {
                    Task { await updater.install() }
                } label: {
                    Label("Mettre à jour (\(release.version))", systemImage: "arrow.down.circle.fill")
                        .font(.system(size: 10.5, weight: .semibold))
                        .padding(.horizontal, 9)
                        .frame(height: 22)
                        .foregroundStyle(theme.onAccent)
                        .background(Capsule().fill(theme.uiAccent))
                        .contentShape(Capsule())
                }
                .buttonStyle(PressScaleButtonStyle(scale: 0.94))
                .help("Télécharger et installer Islet \(release.version)")
            case .downloading(_, let progress):
                progressPill("Téléchargement", value: progress)
            case .installing:
                progressPill("Installation", value: nil)
            case .failed(let message):
                Label("Échec", systemImage: "exclamationmark.triangle.fill")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(.orange)
                    .help(message)
            default:
                EmptyView()
            }
        }
        .transition(.scale(scale: 0.8).combined(with: .opacity))
        .animation(.spring(response: 0.35, dampingFraction: 0.8), value: updater.state)
    }

    private func progressPill(_ title: String, value: Double?) -> some View {
        HStack(spacing: 6) {
            if let value {
                ProgressView(value: value).progressViewStyle(.circular).controlSize(.mini)
            } else {
                ProgressView().controlSize(.mini)
            }
            Text(title).font(.system(size: 10.5, weight: .semibold))
        }
        .padding(.horizontal, 9)
        .frame(height: 22)
        .background(Capsule().fill(.primary.opacity(0.1)))
    }
}
