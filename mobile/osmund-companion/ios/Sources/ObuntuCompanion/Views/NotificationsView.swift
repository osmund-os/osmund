import SwiftUI

/// Live redacted desktop notifications pushed from `GET /api/events`.
struct NotificationsView: View {
    @Environment(\.colorScheme) private var colorScheme
    @ObservedObject var client: CompanionClient

    private var palette: OsmundPalette { OsmundPalette.forScheme(colorScheme) }

    var body: some View {
        List {
            if client.notifications.isEmpty {
                Text("No desktop notifications yet. Redacted alerts from your OSmund computer appear here automatically.")
                    .font(.subheadline)
                    .foregroundStyle(palette.muted)
                    .listRowBackground(palette.surface)
            } else {
                ForEach(client.notifications) { item in
                    let isCritical = item.urgency >= 2
                    VStack(alignment: .leading, spacing: 4) {
                        Text(item.app.isEmpty ? "OSmund" : item.app)
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(isCritical ? palette.accent : palette.info)
                        Text(item.title.isEmpty ? item.app : item.title)
                            .font(.headline)
                            .foregroundStyle(palette.text)
                        if !item.body.isEmpty {
                            Text(item.body)
                                .font(.subheadline)
                                .foregroundStyle(palette.muted)
                        }
                    }
                    .padding(.vertical, 4)
                    .listRowBackground(palette.surface)
                }
            }
        }
        .scrollContentBackground(.hidden)
        .background(palette.bg)
        .navigationTitle("Alerts")
        .refreshable {
            await client.refreshNow()
        }
    }
}
