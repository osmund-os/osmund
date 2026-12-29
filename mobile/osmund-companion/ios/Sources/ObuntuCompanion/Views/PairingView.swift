import SwiftUI

/// QR + 2FA computer login password pairing screen.
/// Supports `osm1://pair?...`, `obp1://pair?...`, and `https://host:port/pair#t=...&k=...` QR codes with direct TLS pinning.
struct PairingView: View {
    @Environment(\.colorScheme) private var colorScheme
    @ObservedObject var client: CompanionClient
    let initialUri: String
    let onDone: () -> Void

    @State private var qrText: String = ""
    @State private var parsedQr: QrPairingPayload?
    @State private var verifiedUser: String?
    @State private var deviceName: String = "iPhone"
    @State private var loginPassword: String = ""
    @State private var busy: Bool = false
    @State private var errorMessage: String?

    private var palette: OsmundPalette { OsmundPalette.forScheme(colorScheme) }

    var body: some View {
        Form {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    OsmundWordmarkView(crestWidth: 32, subtitle: "Companion")
                    Text("Approve admin prompts, USB requests, and security alerts from your OSmund computer — directly over your private network.")
                        .font(.footnote)
                        .foregroundStyle(palette.muted)
                }
                .padding(.vertical, 4)
            }
            .listRowBackground(palette.surface)

            Section("Scan or Paste Pairing QR") {
                Text("On OSmund, open Super+Space → Connect → Phone companion → Pair a phone, then scan the QR code or open the osm1:// or obp1:// link.")
                    .font(.footnote)
                    .foregroundStyle(palette.muted)
                TextField("osm1://pair?... or https://.../pair#...", text: $qrText)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .onChange(of: qrText) { newValue in
                        verifyQr(newValue)
                    }
            }
            .listRowBackground(palette.surface)

            if let qr = parsedQr {
                Section("Verified Computer") {
                    LabeledContent("Host", value: qr.baseUrl)
                    LabeledContent("Key Pin", value: qr.identityFingerprint)
                    if let user = verifiedUser {
                        LabeledContent("Account", value: user)
                    }
                }
                .listRowBackground(palette.surface)

                Section("Two-Factor Pairing") {
                    TextField("Phone Name", text: $deviceName)
                    SecureField("Computer Login Password", text: $loginPassword)
                        .textContentType(.password)
                    Text("Encrypted end-to-end (ML-KEM-768 + P-256 / AES-256-GCM) for your OSmund computer only. Direct TLS pinning is used — no .mobileconfig CA profile is needed.")
                        .font(.caption)
                        .foregroundStyle(palette.muted)

                    Button {
                        performPair(qr: qr)
                    } label: {
                        HStack {
                            Spacer()
                            if busy {
                                ProgressView()
                            } else {
                                Text("Pair & Pin Certificate").fontWeight(.semibold)
                            }
                            Spacer()
                        }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(busy || verifiedUser == nil || loginPassword.isEmpty)
                }
                .listRowBackground(palette.surface)
            }

            if let errorMessage {
                Section {
                    Text(errorMessage)
                        .foregroundStyle(palette.danger)
                }
                .listRowBackground(palette.surface)
            }
        }
        .scrollContentBackground(.hidden)
        .background(palette.bg)
        .navigationTitle("Pair with OSmund")
        .onAppear {
            if !initialUri.isEmpty && qrText.isEmpty {
                qrText = initialUri
                verifyQr(initialUri)
            }
        }
    }

    private func verifyQr(_ raw: String) {
        parsedQr = QrPairingPayload.parse(raw)
        verifiedUser = nil
        errorMessage = nil
        guard let qr = parsedQr else { return }
        busy = true
        Task {
            do {
                let pk = try await client.fetchPairKey(qr: qr)
                verifiedUser = pk.user.isEmpty ? "your computer account" : pk.user
            } catch {
                errorMessage = error.localizedDescription
            }
            busy = false
        }
    }

    private func performPair(qr: QrPairingPayload) {
        let pw = loginPassword
        loginPassword = ""
        errorMessage = nil
        busy = true
        Task {
            do {
                _ = try await client.pair(qr: qr, deviceName: deviceName, loginPassword: pw)
                onDone()
            } catch {
                errorMessage = error.localizedDescription
            }
            busy = false
        }
    }
}
