// OSmund Mobile WebUSB Fastboot Protocol Driver (`https://osmund.uk/mobile/install`)
// Zero external dependencies. Runs directly in Chromium/Brave/Vanadium/Edge via WebUSB
// and is unit-tested in Node.js (`os/mobile/tests/test-webusb-fastboot.mjs`).
//
// Implements the official Android Fastboot USB bulk-transfer specification:
//   USB Interface: class 0xFF (Vendor Specific), subclass 0x42 (ADB/Fastboot), protocol 0x03 (Fastboot)
//   Response prefixes: "OKAY", "DATA<8-hex>", "INFO", "FAIL"

const FASTBOOT_USB_FILTER = Object.freeze({
    classCode: 0xff,
    subclassCode: 0x42,
    protocolCode: 0x03,
});

const DEFAULT_MAX_DOWNLOAD_BYTES = 128 * 1024 * 1024; // 128 MiB conservative fallback
const USB_PACKET_CHUNK = 1024 * 1024; // 1 MiB bulk write chunks for responsive progress UI

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

/**
 * Parses a single 64-byte Fastboot status packet (`OKAY`, `DATA`, `INFO`, `FAIL`).
 */
function parseFastbootResponse(bytes) {
    const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const raw = textDecoder.decode(view).replace(/\0+$/, "");
    const status = raw.slice(0, 4);
    const payload = raw.slice(4);
    if (!["OKAY", "DATA", "INFO", "FAIL"].includes(status)) {
        throw new Error(`Invalid Fastboot response frame: "${raw}"`);
    }
    return { status, payload };
}

/**
 * Formats a Fastboot `download:<8-digit lowercase hex>` command header.
 */
function formatDownloadCommand(byteLength) {
    if (!Number.isInteger(byteLength) || byteLength < 0 || byteLength > 0xffffffff) {
        throw new Error(`Invalid Fastboot download size: ${byteLength}`);
    }
    return `download:${byteLength.toString(16).padStart(8, "0")}`;
}

/**
 * Resolves a Fastboot `getvar:product` value (e.g. `raven`, `FP5`, `enchilada`, `shiba`)
 * against the OSmund Mobile Web Installer device catalog.
 */
function resolveDeviceFromCatalog(catalog, fastbootProduct) {
    const needle = String(fastbootProduct || "").trim().toLowerCase();
    for (const dev of catalog.devices || []) {
        const products = (dev.fastboot_products || []).map((p) => String(p).toLowerCase());
        if (products.includes(needle) || String(dev.codename).toLowerCase() === needle) {
            return { matched: true, device: dev };
        }
    }
    const fallback = (catalog.devices || []).find((d) => d.codename === "generic-arm64-phone") || null;
    return { matched: false, device: fallback };
}

/**
 * Computes lowercase hex SHA-256 using standard Web Crypto (`crypto.subtle.digest`).
 */
async function sha256Hex(data) {
    const subtle = globalThis.crypto && globalThis.crypto.subtle;
    if (!subtle) {
        throw new Error("Web Crypto API (crypto.subtle) is required for image SHA-256 verification.");
    }
    const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
    const digest = await subtle.digest("SHA-256", bytes);
    return Array.from(new Uint8Array(digest))
        .map((b) => b.toString(16).padStart(2, "0"))
        .join("");
}

/**
 * Verifies an image buffer against an expected SHA-256 digest before flashing a single byte.
 */
async function verifyArtifactSha256(name, data, expectedSha256) {
    const actual = await sha256Hex(data);
    const expected = String(expectedSha256 || "").trim().toLowerCase();
    if (!/^[0-9a-f]{64}$/.test(expected)) {
        throw new Error(`${name}: invalid expected SHA-256 format`);
    }
    if (actual !== expected) {
        throw new Error(`${name}: SHA-256 mismatch (expected ${expected}, got ${actual}) — flashing aborted!`);
    }
    return actual;
}

/**
 * Real WebUSB transport adapter wrapping `USBDevice`.
 */
class WebUsbTransport {
    constructor(usbDevice) {
        this.device = usbDevice;
        this.interfaceNumber = null;
        this.epIn = null;
        this.epOut = null;
    }

    async open() {
        await this.device.open();
        if (this.device.configuration === null) {
            await this.device.selectConfiguration(1);
        }
        for (const iface of this.device.configuration.interfaces) {
            for (const alt of iface.alternates) {
                if (
                    alt.interfaceClass === FASTBOOT_USB_FILTER.classCode &&
                    alt.interfaceSubclass === FASTBOOT_USB_FILTER.subclassCode &&
                    alt.interfaceProtocol === FASTBOOT_USB_FILTER.protocolCode
                ) {
                    this.interfaceNumber = iface.interfaceNumber;
                    await this.device.claimInterface(this.interfaceNumber);
                    for (const ep of alt.endpoints) {
                        if (ep.direction === "in") this.epIn = ep.endpointNumber;
                        if (ep.direction === "out") this.epOut = ep.endpointNumber;
                    }
                    if (this.epIn === null || this.epOut === null) {
                        throw new Error("Fastboot USB interface missing bulk IN/OUT endpoints.");
                    }
                    return;
                }
            }
        }
        throw new Error("No Fastboot USB interface (class 0xFF / subclass 0x42 / protocol 0x03) found.");
    }

    async write(bytes) {
        const res = await this.device.transferOut(this.epOut, bytes);
        if (res.status !== "ok") {
            throw new Error(`USB bulk transferOut failed: ${res.status}`);
        }
    }

    async read(length = 64) {
        const res = await this.device.transferIn(this.epIn, length);
        if (res.status !== "ok") {
            throw new Error(`USB bulk transferIn failed: ${res.status}`);
        }
        return new Uint8Array(res.data.buffer, res.data.byteOffset, res.data.byteLength);
    }

    async close() {
        if (this.interfaceNumber !== null) {
            try {
                await this.device.releaseInterface(this.interfaceNumber);
            } catch (_) {}
        }
        try {
            await this.device.close();
        } catch (_) {}
    }
}

/**
 * High-level Fastboot protocol client usable over real WebUSB or a dry-run simulator transport.
 */
class FastbootClient {
    constructor(transport, onLog = () => {}) {
        this.transport = transport;
        this.onLog = onLog;
    }

    async sendCommand(cmd) {
        this.onLog(`> fastboot ${cmd}`);
        await this.transport.write(textEncoder.encode(cmd));
        while (true) {
            const raw = await this.transport.read(64);
            const resp = parseFastbootResponse(raw);
            if (resp.status === "INFO") {
                this.onLog(`(bootloader) ${resp.payload}`);
                continue;
            }
            if (resp.status === "FAIL") {
                throw new Error(`Fastboot command "${cmd}" failed: ${resp.payload}`);
            }
            return resp;
        }
    }

    async getVar(name) {
        const resp = await this.sendCommand(`getvar:${name}`);
        return resp.payload.trim();
    }

    async probeDevice() {
        const product = await this.getVar("product");
        const unlocked = (await this.getVar("unlocked")).toLowerCase() === "yes";
        const currentSlot = await this.getVar("current-slot").catch(() => "a");
        const maxDlHex = await this.getVar("max-download-size").catch(() => "");
        const maxDownloadBytes = maxDlHex ? parseInt(maxDlHex, 16) || DEFAULT_MAX_DOWNLOAD_BYTES : DEFAULT_MAX_DOWNLOAD_BYTES;
        return { product, unlocked, currentSlot, maxDownloadBytes };
    }

    async downloadBuffer(bytes, onProgress = () => {}) {
        const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
        const resp = await this.sendCommand(formatDownloadCommand(view.byteLength));
        if (resp.status !== "DATA") {
            throw new Error(`Expected DATA response for download, got ${resp.status}`);
        }
        let sent = 0;
        while (sent < view.byteLength) {
            const end = Math.min(sent + USB_PACKET_CHUNK, view.byteLength);
            await this.transport.write(view.subarray(sent, end));
            sent = end;
            onProgress(sent, view.byteLength);
        }
        while (true) {
            const fin = parseFastbootResponse(await this.transport.read(64));
            if (fin.status === "INFO") {
                this.onLog(`(bootloader) ${fin.payload}`);
                continue;
            }
            if (fin.status !== "OKAY") {
                throw new Error(`Download completion failed: ${fin.status} ${fin.payload}`);
            }
            return;
        }
    }

    async flashVerifiedPartition(partition, imageBytes, expectedSha256, onProgress = () => {}) {
        const verifiedHex = await verifyArtifactSha256(partition, imageBytes, expectedSha256);
        this.onLog(`Verified ${partition} SHA-256: ${verifiedHex.slice(0, 16)}...`);
        await this.downloadBuffer(imageBytes, onProgress);
        const resp = await this.sendCommand(`flash:${partition}`);
        this.onLog(`Flashed ${partition}: ${resp.status}`);
        return verifiedHex;
    }

    async unlockBootloader() {
        return this.sendCommand("flashing unlock");
    }

    async lockBootloader() {
        return this.sendCommand("flashing lock");
    }

    async reboot() {
        return this.sendCommand("reboot");
    }
}

/**
 * Deterministic in-memory Dry-Run Fastboot Simulator (for browser preview & Node CI tests).
 */
class SimulatedFastbootTransport {
    constructor(product = "raven", unlocked = false) {
        this.product = product;
        this.unlocked = unlocked;
        this.expectedBytes = 0;
        this.receivedBytes = 0;
        this.queue = [];
        this.flashedPartitions = [];
    }

    async open() {}
    async close() {}

    _push(msg) {
        this.queue.push(textEncoder.encode(msg));
    }

    async write(bytes) {
        const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
        if (this.expectedBytes > 0) {
            this.receivedBytes += view.byteLength;
            if (this.receivedBytes >= this.expectedBytes) {
                this.expectedBytes = 0;
                this.receivedBytes = 0;
                this._push("OKAY");
            }
            return;
        }

        const cmd = textDecoder.decode(view);
        if (cmd === "getvar:product") this._push(`OKAY${this.product}`);
        else if (cmd === "getvar:unlocked") this._push(`OKAY${this.unlocked ? "yes" : "no"}`);
        else if (cmd === "getvar:current-slot") this._push("OKAYa");
        else if (cmd === "getvar:max-download-size") this._push("OKAY0x10000000");
        else if (cmd.startsWith("download:")) {
            this.expectedBytes = parseInt(cmd.slice(9), 16);
            this.receivedBytes = 0;
            this._push(`DATA${cmd.slice(9)}`);
        } else if (cmd.startsWith("flash:")) {
            this.flashedPartitions.push(cmd.slice(6));
            this._push("INFOWriting verified OSmund Mobile partition...");
            this._push("OKAY");
        } else if (cmd === "flashing unlock") {
            this.unlocked = true;
            this._push("OKAY");
        } else if (cmd === "flashing lock") {
            this.unlocked = false;
            this._push("OKAY");
        } else if (cmd === "reboot") {
            this._push("OKAY");
        } else {
            this._push(`FAILunknown command ${cmd}`);
        }
    }

    async read() {
        if (this.queue.length === 0) {
            throw new Error("SimulatedFastbootTransport queue underflow");
        }
        return this.queue.shift();
    }
}

async function requestFastbootUsbDevice() {
    if (!globalThis.navigator || !globalThis.navigator.usb) {
        throw new Error("WebUSB is not supported in this browser. Open https://osmund.uk/mobile/install in Chromium, Brave, Vanadium, or Edge.");
    }
    return globalThis.navigator.usb.requestDevice({ filters: [FASTBOOT_USB_FILTER] });
}

const api = {
    FASTBOOT_USB_FILTER,
    parseFastbootResponse,
    formatDownloadCommand,
    resolveDeviceFromCatalog,
    sha256Hex,
    verifyArtifactSha256,
    WebUsbTransport,
    FastbootClient,
    SimulatedFastbootTransport,
    requestFastbootUsbDevice,
};

if (typeof module !== "undefined" && module.exports) {
    module.exports = api;
} else if (typeof window !== "undefined") {
    window.OSmundFastboot = api;
}
