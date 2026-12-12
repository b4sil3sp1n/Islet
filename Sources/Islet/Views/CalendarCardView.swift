import AppKit
import SwiftUI

struct CalendarCardView: View {
    @ObservedObject var calendar: CalendarService
    @ObservedObject var pager: WeekPager
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            header
                .frame(height: 22)
            WeekPagerView(calendar: calendar, pager: pager, dayColor: dayColor)
            content
                .frame(maxHeight: .infinity, alignment: .top)
        }
    }

    // MARK: - Header

    private var header: some View {
        let today = Calendar.current.isDateInToday(calendar.selectedDay)
        return HStack(spacing: 6) {
            DayTitle(day: calendar.selectedDay, short: !today)
            Spacer(minLength: 4)
            WeekNavigation(showsToday: !today, weekTitle: calendar.weekTitle,
                           previous: { pager.go(-1) },
                           today: { pager.goToToday() },
                           next: { pager.go(1) })
        }
    }

    private func dayColor(selected: Bool, today: Bool) -> Color {
        switch (selected, today) {
        case (true, true): .white
        case (true, false): scheme == .dark ? .black : .white
        case (false, true): .red
        case (false, false): .primary.opacity(0.85)
        }
    }

    @ViewBuilder
    private var content: some View {
        switch calendar.access {
        case .notDetermined:
            permissionPrompt(text: "Affichez vos événements ici.", button: "Autoriser l'accès") {
                calendar.requestAccess()
            }
        case .denied:
            permissionPrompt(text: "L'accès au calendrier est désactivé.", button: "Ouvrir les Réglages") {
                calendar.openPrivacySettings()
            }
        case .granted:
            // The day's list follows the move: it slides in from the side the user went to.
            ZStack {
                Group {
                    if calendar.events.isEmpty {
                        Text("Rien de prévu")
                            .foregroundStyle(.primary.opacity(0.55))
                            .font(.system(size: 12, weight: .medium))
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else {
                        VerticalScroll {
                            LazyVStack(spacing: 5) {
                                ForEach(calendar.events) { event in
                                    EventRow(event: event)
                                        .onTapGesture { calendar.openCalendarApp() }
                                }
                            }
                        }
                    }
                }
                .id(calendar.eventsDay)
                .transition(.asymmetric(
                    insertion: .modifier(active: DaySlide(progress: 0, direction: calendar.direction),
                                         identity: DaySlide(progress: 1, direction: calendar.direction)),
                    removal: .opacity.animation(.easeOut(duration: 0.12))))
            }
            .animation(.spring(response: 0.38, dampingFraction: 0.88), value: calendar.eventsDay)
        }
    }

    private func permissionPrompt(text: String, button: String, action: @escaping () -> Void) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(text)
                .font(.system(size: 11))
                .foregroundStyle(.primary.opacity(0.55))
            Button(button, action: action)
                .buttonStyle(PillButtonStyle())
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
    }
}

private struct EventRow: View {
    var event: CalendarService.Event
    @State private var hovering = false

    private var color: Color { Color(nsColor: event.color) }

    var body: some View {
        let ongoing = event.isOngoing()
        // (Screenshots show the day as planned, whatever the hour they're made at.)
        let past = !event.isAllDay && event.end < Date() && !SnapshotMode.isActive

        HStack(spacing: 8) {
            Capsule()
                .fill(color)
                .frame(width: 3)
                .padding(.vertical, 2)
            VStack(alignment: .leading, spacing: 1) {
                Text(event.title)
                    .font(.system(size: 12, weight: .medium))
                    .lineLimit(1)
                Text(timeText)
                    .font(.system(size: 10, weight: .medium).monospacedDigit())
                    .foregroundStyle(.primary.opacity(0.5))
                    .lineLimit(1)
            }
            Spacer(minLength: 4)
            if ongoing {
                Text("En cours")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(color)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Capsule().fill(color.opacity(0.2)))
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 5)
        .background(
            RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(.primary.opacity(hovering ? 0.1 : 0.05))
        )
        .opacity(past ? 0.45 : 1)
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
    }

    private var timeText: String {
        if event.isAllDay { return "Toute la journée" }
        let start = event.start.formatted(date: .omitted, time: .shortened)
        let end = event.end.formatted(date: .omitted, time: .shortened)
        if let location = event.location, !location.isEmpty {
            return "\(start) – \(end) · \(location)"
        }
        return "\(start) – \(end)"
    }
}

private extension Font.Weight {
    init(_ weight: NSFont.Weight) {
        self = weight == .bold ? .bold : .medium
    }
}

// MARK: - Week pager

/// Drives the week strip: follows a swipe (trackpad or mouse drag), then turns a whole
/// page on the island's spring. Shared with the window controller, which feeds it the
/// two-finger swipes made over the calendar.
@MainActor
final class WeekPager: ObservableObject {
    /// Live offset of the fingers, in points.
    @Published private(set) var drag: CGFloat = 0
    /// Where the pages stand, in pages from rest (animated to 0 by a turn).
    @Published private(set) var shift: CGFloat = 0
    /// During a turn, the week being left, on the side it leaves toward (for "Aujourd'hui"
    /// from weeks away, it isn't the natural neighbour).
    @Published private(set) var outgoing: (index: Int, week: Date, selected: Date)?
    /// Width of one page (set by the view).
    var width: CGFloat = 240
    weak var calendar: CalendarService?
    private(set) var isTurning = false

    static let turn = Animation.spring(response: 0.46, dampingFraction: 0.92)

    /// `distance`: the fingers' travel. Follows them closely, with a little resistance
    /// so a page never runs away from under them.
    func track(_ distance: CGFloat) {
        guard !isTurning else { return }
        let limit = width * 0.85
        drag = AnimationTuning.reduceMotion ? 0 : limit * CGFloat(tanh(Double(distance / (limit * 1.1))))
    }

    /// Not far enough: the week settles back.
    func release() {
        guard drag != 0 else { return }
        withAnimation(.spring(response: 0.36, dampingFraction: 0.8)) { drag = 0 }
    }

    /// The next (1) or previous (-1) week, same weekday.
    func go(_ delta: Int) {
        guard let calendar else { return }
        turn(delta) { calendar.shiftWeek(delta) }
    }

    /// Back to today: the selection slides within the week, or the page turns toward it
    /// (from any distance: the week left behind slides out, today's slides in).
    func goToToday() {
        guard let calendar else { return }
        let target = CalendarService.weekStart(of: Date())
        guard target != calendar.weekStart else {
            withAnimation(.spring(response: 0.32, dampingFraction: 0.8)) { calendar.select(Date()) }
            return
        }
        turn(target > calendar.weekStart ? 1 : -1) { calendar.select(Date()) }
    }

    /// The model moves to the new week at once (title and events change during the turn,
    /// not after it); the pages are shifted back by exactly one page in the same instant,
    /// so nothing moves on screen, then slide home on the spring.
    private func turn(_ delta: Int, change: () -> Void) {
        guard !isTurning, let calendar else { return }
        if Preferences.bool(Preferences.Key.hapticFeedback) {
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
        }
        guard !AnimationTuning.reduceMotion else {
            withAnimation(.easeInOut(duration: 0.2)) { change() }
            drag = 0
            return
        }
        isTurning = true
        let leaving = (index: -delta, week: calendar.weekStart, selected: calendar.selectedDay)
        // No animation for the swap itself; the title and the day's events still animate
        // their own change, alongside the turn.
        withTransaction(Transaction(animation: nil)) {
            outgoing = leaving
            change()
            shift = CGFloat(delta) + drag / max(width, 1)
            drag = 0
        }
        withAnimation(Self.turn) {
            shift = 0
        } completion: { [weak self] in
            guard let self else { return }
            self.outgoing = nil
            self.isTurning = false
        }
    }
}

/// Three weeks side by side (previous, shown, next); only the middle one is in view.
/// Swiping reveals the neighbour, which then slides in as a whole page.
private struct WeekPagerView: View {
    @ObservedObject var calendar: CalendarService
    @ObservedObject var pager: WeekPager
    var dayColor: (Bool, Bool) -> Color

    @Namespace private var selection

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            HStack(spacing: 0) {
                // Identified by their week: a page keeps its view as it moves between
                // slots, so a turn only repositions what's already drawn.
                ForEach(pages, id: \.week) { page in
                    strip(week: page.week, selected: page.selected)
                        .frame(width: width)
                }
            }
            .offset(x: (pager.shift - 1) * width + pager.drag)
            .onAppear { pager.width = width }
            .onChange(of: width) { _, value in pager.width = value }
        }
        .frame(height: 41)
        // Soft edges while pages slide past.
        .mask {
            LinearGradient(stops: [.init(color: .clear, location: 0), .init(color: .black, location: 0.04),
                                   .init(color: .black, location: 0.96), .init(color: .clear, location: 1)],
                           startPoint: .leading, endPoint: .trailing)
        }
        .contentShape(Rectangle())
        // Mouse: drag the strip sideways (a click on a day still selects it).
        .gesture(
            DragGesture(minimumDistance: 10)
                .onChanged { gesture in
                    guard abs(gesture.translation.width) > abs(gesture.translation.height) else { return }
                    pager.track(gesture.translation.width)
                }
                .onEnded { gesture in
                    let moved = gesture.translation.width, flung = gesture.predictedEndTranslation.width
                    if abs(moved) > pager.width * 0.28 || abs(flung) > pager.width * 0.55 {
                        pager.go(moved < 0 ? 1 : -1)
                    } else {
                        pager.release()
                    }
                }
        )
        .accessibilityElement(children: .contain)
        .accessibilityLabel(calendar.weekTitle)
        .accessibilityAction(named: "Semaine précédente") { pager.go(-1) }
        .accessibilityAction(named: "Semaine suivante") { pager.go(1) }
    }

    /// Previous, shown and next week; the week being left takes its side during a turn.
    private var pages: [(week: Date, selected: Date)] {
        (-1...1).map { index in
            if let outgoing = pager.outgoing, outgoing.index == index {
                return (outgoing.week, outgoing.selected)
            }
            let week = Self.week(calendar.weekStart, offset: index)
            return (week, selectedDay(in: week, offset: index))
        }
    }

    private static func week(_ start: Date, offset: Int) -> Date {
        Calendar.current.date(byAdding: .weekOfYear, value: offset, to: start) ?? start
    }

    /// The shown week: the selected day. A neighbour: the day it will select once turned
    /// to (same weekday, or today in the current week), so the swap is seamless.
    private func selectedDay(in week: Date, offset: Int) -> Date {
        guard offset != 0 else { return calendar.selectedDay }
        let calendarAPI = Calendar.current
        if calendarAPI.isDate(week, equalTo: Date(), toGranularity: .weekOfYear) { return calendarAPI.startOfDay(for: Date()) }
        return calendarAPI.date(byAdding: .weekOfYear, value: offset, to: calendar.selectedDay) ?? calendar.selectedDay
    }

    private func strip(week: Date, selected: Date) -> some View {
        let calendarAPI = Calendar.current
        let days = (0..<7).compactMap { calendarAPI.date(byAdding: .day, value: $0, to: week) }
        return HStack(spacing: 0) {
            ForEach(days, id: \.self) { day in
                let isSelected = calendarAPI.isDate(day, inSameDayAs: selected)
                let isToday = calendarAPI.isDateInToday(day)
                Button {
                    withAnimation(.spring(response: 0.3, dampingFraction: 0.8)) { calendar.select(day) }
                } label: {
                    VStack(spacing: 1) {
                        Text(day.formatted(.dateTime.weekday(.narrow)))
                            .font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(.primary.opacity(0.4))
                        let weight: NSFont.Weight = isSelected || isToday ? .bold : .medium
                        ZStack {
                            if isSelected {
                                Circle()
                                    .fill(isToday ? Color.red : .primary)
                                    .frame(width: 24, height: 24)
                                    // One per week: the selection slides within a week.
                                    .matchedGeometryEffect(id: "day-\(week.timeIntervalSinceReferenceDate)", in: selection)
                            }
                            // Proportional digits, centred on their cap height rather than on
                            // the line box (more room below the baseline than above the digits).
                            Text(day.formatted(.dateTime.day()))
                                .font(.system(size: 12, weight: Font.Weight(weight)))
                                .foregroundStyle(dayColor(isSelected, isToday))
                                .alignmentGuide(VerticalAlignment.center) { d in
                                    d[.firstTextBaseline] - NSFont.systemFont(ofSize: 12, weight: weight).capHeight / 2
                                }
                        }
                        .frame(width: 24, height: 24)
                        // Something planned that day.
                        Circle()
                            .fill(isToday ? Color.red.opacity(0.8) : Color.primary.opacity(0.4))
                            .frame(width: 4, height: 4)
                            .opacity(calendar.busyDays.contains(calendarAPI.startOfDay(for: day)) && !isSelected ? 1 : 0)
                            .scaleEffect(calendar.busyDays.contains(calendarAPI.startOfDay(for: day)) && !isSelected ? 1 : 0.3)
                            .animation(.spring(response: 0.3, dampingFraction: 0.7), value: isSelected)
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
                }
                .buttonStyle(PressScaleButtonStyle(scale: 0.88))
                .accessibilityLabel(day.formatted(date: .complete, time: .omitted)
                                    + (calendar.busyDays.contains(calendarAPI.startOfDay(for: day)) ? ", événements prévus" : ""))
                .accessibilityAddTraits(isSelected ? .isSelected : [])
            }
        }
    }
}

/// ‹ Aujourd'hui › in one capsule; "Aujourd'hui" opens up between the arrows when the
/// selected day isn't today.
private struct WeekNavigation: View {
    var showsToday: Bool
    var weekTitle: String
    var previous: () -> Void
    var today: () -> Void
    var next: () -> Void

    var body: some View {
        HStack(spacing: 0) {
            arrow("chevron.left", help: "Semaine précédente", action: previous)
            if showsToday {
                Button(action: today) {
                    Text("Aujourd'hui")
                        .font(.system(size: 10.5, weight: .semibold))
                        .fixedSize()
                        .padding(.horizontal, 4)
                        .frame(height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(PressScaleButtonStyle(scale: 0.92))
                .help("Revenir à aujourd'hui")
                .transition(.asymmetric(insertion: .scale(scale: 0.6).combined(with: .opacity).animation(.spring(response: 0.32, dampingFraction: 0.75).delay(0.05)),
                                        removal: .scale(scale: 0.6).combined(with: .opacity).animation(.easeOut(duration: 0.12))))
            }
            arrow("chevron.right", help: "Semaine suivante", action: next)
        }
        .padding(.horizontal, 1)
        .islandGlass(Capsule())
        .animation(.spring(response: 0.34, dampingFraction: 0.8), value: showsToday)
        .help(weekTitle)
    }

    private func arrow(_ symbol: String, help: String, action: @escaping () -> Void) -> some View {
        ArrowButton(symbol: symbol, help: help, action: action)
    }
}

private struct ArrowButton: View {
    var symbol: String
    var help: String
    var action: () -> Void
    @State private var hovering = false
    @State private var nudge = 0

    var body: some View {
        Button {
            nudge += 1
            action()
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 9.5, weight: .bold))
                .foregroundStyle(.primary.opacity(hovering ? 0.95 : 0.6))
                // A small push in the arrow's direction at each click.
                .symbolEffect(.bounce.byLayer, value: nudge)
                .frame(width: 22, height: 22)
                .background(Circle().fill(.primary.opacity(hovering ? 0.1 : 0)).padding(2))
                .contentShape(Circle())
        }
        .buttonStyle(PressScaleButtonStyle(scale: 0.85))
        .onHover { hovering = $0 }
        .animation(.easeOut(duration: 0.15), value: hovering)
        .help(help)
        .accessibilityLabel(help)
    }
}

/// The day's events arriving from the side the user moved to.
private struct DaySlide: ViewModifier {
    var progress: CGFloat
    var direction: Int

    func body(content: Content) -> some View {
        content
            .offset(x: CGFloat(direction) * 22 * (1 - progress))
            .opacity(Double(progress))
    }
}

/// The selected day, written out, with the original rolling-digits change (up when going
/// later, down when going earlier). It changes at the start of a page turn, together with
/// it, and its form only depends on the day (no switch between forms mid-animation).
private struct DayTitle: View {
    var day: Date
    /// Shorter form, when the "Aujourd'hui" button takes room in the header.
    var short: Bool

    var body: some View {
        let text = Self.text(day, short: short)
        Text(text)
            .font(.system(size: 13, weight: .semibold))
            .lineLimit(1)
            .fixedSize()
            .contentTransition(.numericText(value: day.timeIntervalSinceReferenceDate))
            .animation(.spring(response: 0.4, dampingFraction: 0.86), value: text)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// "Samedi 12 décembre", or "Sam. 19 déc." (French doesn't capitalise months).
    static func text(_ day: Date, short: Bool) -> String {
        let format: Date.FormatStyle = short ? .dateTime.weekday(.abbreviated).day().month(.abbreviated)
                                             : .dateTime.weekday(.wide).day().month(.wide)
        let text = day.formatted(format)
        return text.prefix(1).uppercased() + text.dropFirst()
    }
}
