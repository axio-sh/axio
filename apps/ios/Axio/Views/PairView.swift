import SwiftUI

/// Add a computer. The form is all here; the button stays off until the
/// pairing and TLS code passes its security review.
struct PairView: View {
    @State private var model: PairModel

    init(store: RemoteStore) { _model = State(initialValue: PairModel(store: store)) }

    var body: some View {
        @Bindable var m = model
        Form {
            Section {
                VStack(alignment: .leading, spacing: Space.sm) {
                    Text("On your computer run")
                        .font(TypeToken.body)
                    Text("axio serve pair")
                        .font(TypeToken.monoAsk)
                        .padding(.horizontal, Space.md)
                        .padding(.vertical, Space.xs)
                        .background(Color(token: Tokens.sunken), in: RoundedRectangle(cornerRadius: Radius.md))
                        .textSelection(.enabled)
                }
                .accessibilityElement(children: .combine)
            }
            Section {
                VStack(spacing: Space.md) {
                    Image(systemName: "qrcode.viewfinder")
                        .font(.system(size: 44))
                        .foregroundStyle(Color(token: Tokens.muted))
                        .accessibilityHidden(true)
                    Text("Scanning the code arrives with pairing.")
                        .font(TypeToken.label)
                        .foregroundStyle(Color(token: Tokens.muted))
                        .multilineTextAlignment(.center)
                }
                .frame(maxWidth: .infinity, minHeight: 140)
            } header: {
                Text("Scan the QR code")
            }
            Section {
                LabeledContent("Address") {
                    TextField("studio-mac.example.ts.net:7717", text: $m.address)
                        .textContentType(.URL)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(TypeToken.mono)
                }
                LabeledContent("Code") {
                    TextField("7K3M-Q9TD-XW4P-HB2R", text: $m.code)
                        .textInputAutocapitalization(.characters)
                        .autocorrectionDisabled()
                        .font(TypeToken.mono)
                }
                LabeledContent("Name") {
                    TextField("iPhone", text: $m.name)
                }
            } header: {
                Text("Or type it")
            } footer: {
                Text(model.codeHint)
                    .foregroundStyle(Color(token: model.codeValid ? Tokens.successText : Tokens.muted))
            }
            Section {
                Button(action: model.pair) {
                    VStack(alignment: .leading, spacing: Space.xxs) {
                        Text("Pair").font(TypeToken.title)
                        Text(PairModel.unavailable).font(TypeToken.label)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .disabled(!model.canPair)
                .accessibilityLabel("Pair. \(PairModel.unavailable)")
                .accessibilityIdentifier("pair")
                if let error = model.error {
                    Text(error).foregroundStyle(Color(token: Tokens.error))
                }
            }
        }
        .navigationTitle("Add a computer")
        .navigationBarTitleDisplayMode(.inline)
    }
}

struct ComputersView: View {
    @Environment(RemoteStore.self) private var store
    @Binding var path: [Route]

    var body: some View {
        List {
            Section {
                ForEach(store.computers) { c in
                    Button {
                        if case .identityChanged = c.state { path.append(.identity(c.id)) } else {
                            store.selected = c.id
                            store.refreshRows()
                            path.removeAll()
                        }
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: Space.xxs) {
                                HStack(spacing: Space.sm) {
                                    Text(c.name).font(TypeToken.body).foregroundStyle(Color(token: Tokens.text))
                                    if store.isDemo { DemoBadge() }
                                }
                                Text(c.address).font(TypeToken.mono).foregroundStyle(Color(token: Tokens.muted))
                            }
                            Spacer()
                            ConnectionBadge(state: c.state, text: Self.word(c.state))
                            if c.id == store.selected {
                                Image(systemName: "checkmark").accessibilityLabel("Selected")
                            }
                        }
                    }
                    .accessibilityIdentifier("computer-\(c.name)")
                }
            }
            Section {
                Button { path.append(.pair) } label: { Label("Add a computer", systemImage: "plus") }
            }
        }
        .navigationTitle("Computers")
    }

    static func word(_ s: ConnState) -> String {
        switch s {
        case .online: "online"
        case .connecting: "connecting"
        case .offline: "offline"
        case .identityChanged: "identity changed"
        }
    }
}

/// A known computer presented a different key. The phone never re-pins by
/// itself (mobile design §3.2); the person pairs again or stays away.
struct IdentityChangedView: View {
    @Environment(RemoteStore.self) private var store
    let computerId: String
    @Binding var path: [Route]

    var body: some View {
        let c = store.computers.first { $0.id == computerId }
        ScrollView {
            VStack(alignment: .leading, spacing: Space.lg) {
                Label("\(c?.name ?? "This computer")'s identity changed", systemImage: "exclamationmark.triangle.fill")
                    .font(TypeToken.heading)
                    .foregroundStyle(Color(token: Tokens.warningText))
                    .accessibilityAddTraits(.isHeader)
                if store.isDemo { DemoBadge() }
                if case .identityChanged(let saved, let now)? = c?.state {
                    Grid(alignment: .leading, horizontalSpacing: Space.lg, verticalSpacing: Space.sm) {
                        GridRow {
                            Text("Saved").font(TypeToken.label).foregroundStyle(Color(token: Tokens.muted))
                            Text(saved).font(TypeToken.monoAsk).foregroundStyle(Color(token: Tokens.text))
                        }
                        GridRow {
                            Text("Now").font(TypeToken.label).foregroundStyle(Color(token: Tokens.muted))
                            Text(now).font(TypeToken.monoAsk).foregroundStyle(Color(token: Tokens.text))
                        }
                    }
                    .padding(Space.lg)
                    .background(Color(token: Tokens.surface), in: RoundedRectangle(cornerRadius: Radius.lg))
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("Saved key \(Self.spell(saved)). Key now \(Self.spell(now)).")
                }
                Text("If you did not run `axio serve rekey` on \(c?.name ?? "it"), someone may be imitating it. Axio will not connect until you pair again.")
                    .font(TypeToken.body)
                    .foregroundStyle(Color(token: Tokens.text))
                HStack(spacing: Space.md) {
                    Button("Pair again") { path.append(.pair) }
                        .buttonStyle(.bordered)
                    Button("Disconnect") { path.removeLast() }
                        .buttonStyle(.bordered)
                }
                .tint(Color(token: Tokens.text))
            }
            .padding(Space.xl)
        }
        .navigationTitle("Identity changed")
        .navigationBarTitleDisplayMode(.inline)
    }

    /// Reads a fingerprint one character at a time.
    static func spell(_ s: String) -> String {
        s.filter { $0 != " " }.map(String.init).joined(separator: " ")
    }
}
