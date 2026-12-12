import SwiftUI

@main
struct AxioApp: App {
    @State private var store: RemoteStore

    init() {
        #if DEMO
        let args = ProcessInfo.processInfo.arguments
        // UI tests replay faster; nothing else changes.
        let pacing: DemoRemote.Pacing = args.contains("-uitest") ? .every(0.03) : .every(0.12)
        let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first?.path ?? ""
        _store = State(initialValue: RemoteStore(demo: true) { DemoRemote(storeDir: dir, listener: $0, pacing: pacing) })
        #else
        // No core yet, and no demo data in a Release build: the app opens on
        // its empty, add-a-computer screen.
        _store = State(initialValue: RemoteStore { _ in NoRemote() })
        #endif
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(store)
        }
    }
}

enum Route: Hashable {
    case thread(String)
    case computers
    case pair
    case identity(String)
}

struct RootView: View {
    @Environment(RemoteStore.self) private var store
    @Environment(\.scenePhase) private var phase
    @State private var path: [Route] = []

    var body: some View {
        NavigationStack(path: $path) {
            Group {
                if store.computers.isEmpty {
                    PairView(store: store)
                } else {
                    ThreadsView(path: $path)
                }
            }
            .navigationDestination(for: Route.self) { route in
                switch route {
                case .thread(let session): ThreadScreen(store: store, session: session)
                case .computers: ComputersView(path: $path)
                case .pair: PairView(store: store)
                case .identity(let id): IdentityChangedView(computerId: id, path: $path)
                }
            }
        }
        .tint(Color(token: Tokens.text))
        .onChange(of: phase) { _, new in store.scene(active: new == .active) }
    }
}
