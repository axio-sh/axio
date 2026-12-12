import SwiftUI

/// Start a task in a trusted project on the computer. The phone picks a
/// project from the computer's list and never sends a path (§3.5).
struct NewTaskView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var model: NewTaskModel
    @FocusState private var focused: Bool
    let started: (String) -> Void

    init(store: RemoteStore, started: @escaping (String) -> Void) {
        _model = State(initialValue: NewTaskModel(store: store))
        self.started = started
    }

    var body: some View {
        @Bindable var m = model
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Computer") {
                        HStack(spacing: Space.sm) {
                            Text(model.computerName)
                            if model.store.isDemo { DemoBadge() }
                        }
                    }
                    NavigationLink {
                        ProjectPicker(projects: model.projects, selected: $m.project)
                    } label: {
                        LabeledContent("Project") {
                            if let p = model.project {
                                Text("\(p.name)  \(p.path)").font(TypeToken.mono)
                            } else {
                                Text("Choose")
                            }
                        }
                    }
                    .accessibilityIdentifier("project")
                }
                Section {
                    TextField("What should Axio do?", text: $m.text, axis: .vertical)
                        .lineLimit(4...12)
                        .focused($focused)
                        .accessibilityIdentifier("task-text")
                    Button { m.dictationNotice = true } label: {
                        Label("Dictate", systemImage: "mic")
                    }
                    .accessibilityLabel("Dictate, not available yet")
                } footer: {
                    Text("Runs on \(model.computerName) with this project's settings and permission rules. Only trusted projects show.")
                }
            }
            .navigationTitle("New task")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Start") {
                        if let session = model.start() { started(session) }
                    }
                    .disabled(!model.canStart)
                    .accessibilityIdentifier("start")
                }
            }
            .alert(Dictation.title, isPresented: $m.dictationNotice) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(Dictation.message)
            }
        }
        .onAppear { focused = true }
    }
}

struct ProjectPicker: View {
    let projects: [Project]
    @Binding var selected: Project?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        List(projects) { p in
            Button {
                selected = p
                dismiss()
            } label: {
                HStack(alignment: .firstTextBaseline) {
                    Text(p.name).font(TypeToken.body).foregroundStyle(Color(token: Tokens.text))
                    Text(p.path).font(TypeToken.mono).foregroundStyle(Color(token: Tokens.muted))
                    Spacer()
                    Text(Age.short(p.lastUsedAt) == "now" ? "now" : Age.short(p.lastUsedAt) + " ago")
                        .font(TypeToken.label.monospacedDigit())
                        .foregroundStyle(Color(token: Tokens.muted))
                    if p.id == selected?.id {
                        Image(systemName: "checkmark").accessibilityHidden(true)
                    }
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("\(p.name), \(p.path), used \(Age.spoken(p.lastUsedAt))")
            .accessibilityAddTraits(p.id == selected?.id ? [.isButton, .isSelected] : .isButton)
        }
        .navigationTitle("Project")
    }
}
