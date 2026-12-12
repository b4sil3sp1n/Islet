import AppKit
import EventKit

/// Calendar events via EventKit. Access is only requested when the user taps
/// "Autoriser" in the island — never automatically at launch.
@MainActor
final class CalendarService: ObservableObject {
    struct Event: Identifiable, Equatable {
        let id: String
        let title: String
        let start: Date
        let end: Date
        let isAllDay: Bool
        let color: NSColor
        let location: String?

        func isOngoing(at date: Date = Date()) -> Bool { !isAllDay && start <= date && date < end }
    }

    enum Access { case notDetermined, granted, denied }

    @Published private(set) var access: Access
    @Published private(set) var selectedDay: Date
    /// First day of the week shown in the strip.
    @Published private(set) var weekStart: Date
    @Published private(set) var events: [Event] = []
    /// The day `events` belong to (they arrive a moment after a new day is selected).
    @Published private(set) var eventsDay: Date
    /// Days of the shown week that have at least one event (a dot under the date).
    @Published private(set) var busyDays: Set<Date> = []
    /// Which way the last move went (1 later, -1 earlier): pages slide in from that side.
    @Published private(set) var direction = 0

    /// An event starts in a few minutes.
    var onUpcoming: (@MainActor (Event) -> Void)?

    private let store = EKEventStore()
    private var alertTimer: Timer?
    private var alerted = Set<String>()
    private var observers: [NSObjectProtocol] = []
    private static let alertLeadTime: TimeInterval = 5 * 60

    init() {
        access = Self.currentAccess()
        let today = Calendar.current.startOfDay(for: Date())
        selectedDay = today
        eventsDay = today
        weekStart = Self.weekStart(of: today)

        observers.append(NotificationCenter.default.addObserver(forName: .EKEventStoreChanged, object: store, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.reload() }
        })
        observers.append(NotificationCenter.default.addObserver(forName: .NSCalendarDayChanged, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.select(Date())
            }
        })
        reload()
    }

    static func currentAccess() -> Access {
        switch EKEventStore.authorizationStatus(for: .event) {
        case .fullAccess: .granted
        case .notDetermined: .notDetermined
        default: .denied
        }
    }

    // MARK: - Public API

    var weekDays: [Date] {
        (0..<7).compactMap { Calendar.current.date(byAdding: .day, value: $0, to: weekStart) }
    }

    /// The shown week is the current one.
    var isCurrentWeek: Bool { weekStart == Self.weekStart(of: Date()) }

    /// "Cette semaine", "Semaine prochaine", or the span ("15 – 21 déc.").
    var weekTitle: String {
        let calendar = Calendar.current
        let weeks = calendar.dateComponents([.weekOfYear], from: Self.weekStart(of: Date()), to: weekStart).weekOfYear ?? 0
        switch weeks {
        case 0: return "Cette semaine"
        case 1: return "Semaine prochaine"
        case -1: return "Semaine dernière"
        default:
            guard let end = calendar.date(byAdding: .day, value: 6, to: weekStart) else { return "" }
            let sameMonth = calendar.isDate(weekStart, equalTo: end, toGranularity: .month)
            let first = weekStart.formatted(sameMonth ? .dateTime.day() : .dateTime.day().month(.abbreviated))
            return "\(first) – \(end.formatted(.dateTime.day().month(.abbreviated)))"
        }
    }

    /// Picks a day (moving the strip to its week if needed).
    func select(_ day: Date) {
        let day = Calendar.current.startOfDay(for: day)
        guard day != selectedDay || Self.weekStart(of: day) != weekStart else { return }
        direction = day > selectedDay ? 1 : (day < selectedDay ? -1 : 0)
        selectedDay = day
        let week = Self.weekStart(of: day)
        if week != weekStart { weekStart = week }
        reload()
    }

    /// The previous (-1) or next (1) week, on the same weekday.
    func shiftWeek(_ delta: Int) {
        let calendar = Calendar.current
        guard let week = calendar.date(byAdding: .weekOfYear, value: delta, to: weekStart),
              let day = calendar.date(byAdding: .weekOfYear, value: delta, to: selectedDay) else { return }
        direction = delta > 0 ? 1 : -1
        weekStart = week
        // Back on the current week: today rather than the same weekday.
        selectedDay = Self.weekStart(of: Date()) == week ? calendar.startOfDay(for: Date()) : day
        reload()
    }

    static func weekStart(of date: Date) -> Date {
        let calendar = Calendar.current
        let day = calendar.startOfDay(for: date)
        return calendar.dateInterval(of: .weekOfYear, for: day)?.start ?? day
    }

    func requestAccess() {
        NSApp.activate()
        Task {
            let granted = (try? await store.requestFullAccessToEvents()) ?? false
            access = granted ? .granted : Self.currentAccess()
            reload()
        }
    }

    func openPrivacySettings() {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars") else { return }
        NSWorkspace.shared.open(url)
    }

    func openCalendarApp() {
        guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.iCal") else { return }
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration())
    }

    private var reloadGeneration = 0

    /// Reads the selected day's events and the week's busy days off the main thread (an
    /// EventKit query can take a few milliseconds: never during an animation's first
    /// frames), then publishes them together.
    func reload() {
        guard access == .granted else {
            events = []
            busyDays = []
            eventsDay = selectedDay
            return
        }
        reloadGeneration += 1
        let generation = reloadGeneration
        let store = store, weekStart = weekStart, selectedDay = selectedDay
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Self.fetch(store: store, weekStart: weekStart, selectedDay: selectedDay)
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard generation == self.reloadGeneration else { return }
                    if result.busy != self.busyDays { self.busyDays = result.busy }
                    self.events = result.events
                    self.eventsDay = selectedDay
                    self.scheduleAlertSoon()
                }
            }
        }
    }

    private nonisolated static func fetch(store: EKEventStore, weekStart: Date, selectedDay: Date) -> (events: [Event], busy: Set<Date>) {
        let calendar = Calendar.current
        // One query for the whole week: the selected day's list and the strip's dots.
        guard let weekEnd = calendar.date(byAdding: .day, value: 7, to: weekStart),
              let dayEnd = calendar.date(byAdding: .day, value: 1, to: selectedDay) else { return ([], []) }
        let start = min(weekStart, selectedDay), end = max(weekEnd, dayEnd)
        let week = store.events(matching: store.predicateForEvents(withStart: start, end: end, calendars: nil))

        var busy = Set<Date>()
        for event in week {
            guard let eventStart = event.startDate, let eventEnd = event.endDate else { continue }
            var day = calendar.startOfDay(for: max(eventStart, weekStart))
            // A zero-length event (a reminder-like 0 min slot) still marks its day.
            if eventStart >= weekStart && eventStart < weekEnd { busy.insert(calendar.startOfDay(for: eventStart)) }
            // Multi-day events mark every day they cover (an event ending at midnight doesn't
            // spill over to the next day).
            while day < weekEnd && day < eventEnd {
                busy.insert(day)
                guard let next = calendar.date(byAdding: .day, value: 1, to: day) else { break }
                day = next
            }
        }
        let events = week
            .filter { $0.startDate < dayEnd && ($0.endDate > selectedDay || $0.startDate >= selectedDay) }
            .sorted { lhs, rhs in
                if lhs.isAllDay != rhs.isAllDay { return lhs.isAllDay }
                return lhs.startDate < rhs.startDate
            }
            .map(makeEvent)
        return (events, busy)
    }

    // MARK: - Upcoming event alert

    private var alertWork: DispatchWorkItem?

    /// Browsing the weeks reloads often: the alert (one more query) waits until it settles.
    private func scheduleAlertSoon() {
        alertWork?.cancel()
        let work = DispatchWorkItem { [weak self] in MainActor.assumeIsolated { self?.scheduleAlert() } }
        alertWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 1, execute: work)
    }

    /// One-shot timer aimed at the next event start (minus the lead time): no polling.
    private func scheduleAlert() {
        alertTimer?.invalidate()
        alertTimer = nil
        guard access == .granted else { return }

        let now = Date()
        let predicate = store.predicateForEvents(withStart: now, end: now.addingTimeInterval(24 * 3600), calendars: nil)
        let next = store.events(matching: predicate)
            .filter { !$0.isAllDay && $0.startDate > now }
            .map(Self.makeEvent)
            .filter { !alerted.contains($0.id) }
            .min { $0.start < $1.start }
        guard let next else { return }

        let fireDate = max(next.start.addingTimeInterval(-Self.alertLeadTime), now.addingTimeInterval(1))
        let timer = Timer(fire: fireDate, interval: 0, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.alerted.insert(next.id)
                if Preferences.bool(Preferences.Key.showCalendarAlerts) { self.onUpcoming?(next) }
                self.scheduleAlert()
            }
        }
        timer.tolerance = 5
        RunLoop.main.add(timer, forMode: .common)
        alertTimer = timer
    }

    private nonisolated static func makeEvent(_ event: EKEvent) -> Event {
        Event(
            id: "\(event.calendarItemIdentifier)-\(event.startDate.timeIntervalSince1970)",
            title: event.title?.isEmpty == false ? event.title : "Sans titre",
            start: event.startDate,
            end: event.endDate,
            isAllDay: event.isAllDay,
            color: event.calendar.map { NSColor(cgColor: $0.cgColor) ?? .systemBlue } ?? .systemBlue,
            location: event.location
        )
    }
}

#if DEBUG
extension CalendarService {
    /// Used by the `--snapshot` / `--readme-shots` developer modes only.
    func debugInject(_ sample: [Event]) {
        access = .granted
        events = sample
        eventsDay = selectedDay
        busyDays = Set(sample.map { Calendar.current.startOfDay(for: $0.start) })
    }
}
#endif
