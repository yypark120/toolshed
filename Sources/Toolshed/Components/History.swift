/// Where you have been, for going back and forward the way a browser does.
struct History<Place: Equatable> {
    private(set) var current: Place
    private(set) var past: [Place] = []
    private(set) var future: [Place] = []

    init(_ start: Place) { current = start }

    /// Notes where you are now. Arriving at the previous place (the toolbar's Back button) counts as going back.
    mutating func visit(_ place: Place) {
        guard place != current else { return }
        if place == past.last {
            _ = back()
        } else {
            past.append(current)
            if past.count > 50 { past.removeFirst() }
            future = []
            current = place
        }
    }

    mutating func back() -> Place? {
        guard let place = past.popLast() else { return nil }
        future.append(current)
        current = place
        return place
    }

    mutating func forward() -> Place? {
        guard let place = future.popLast() else { return nil }
        past.append(current)
        current = place
        return place
    }
}
