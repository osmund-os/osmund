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

const INSTALL_PARTITIONS = Object.freeze(["boot_b", "vendor_boot_b", "dtbo_b", "userdata"]);

/**
 * Returns the manifest entry for exactly this fastboot product, or throws.
 */
function validateManifestEntry(manifest, product) {
    if (!manifest || manifest.schema_version !== "2.0.0") {
        throw new Error("Unsupported release manifest.");
    }
    const devices = manifest.devices || {};
    const entry = Object.hasOwn(devices, product) ? devices[product] : null;
    if (!entry || entry.hardware_tested !== true) {
        throw new Error(`There is no hardware-tested image for "${product}" in this release.`);
    }
    if (entry.slot !== "b" || !Array.isArray(entry.bootloaders) || !Array.isArray(entry.steps) || !entry.steps.length) {
        throw new Error("The release manifest is incomplete.");
    }
    const seen = new Set();
    for (const step of entry.steps) {
        if (!INSTALL_PARTITIONS.includes(step.partition) || seen.has(step.partition)) {
            throw new Error(`The release manifest may not write "${step.partition}".`);
        }
        seen.add(step.partition);
        if (!Array.isArray(step.files) || !step.files.length || (step.partition !== "userdata" && step.files.length !== 1)) {
            throw new Error(`${step.partition}: unexpected number of image files.`);
        }
        for (const file of step.files) {
            if (
                !/^[0-9A-Za-z._-]+$/.test(file.name || "") ||
                !Number.isSafeInteger(file.size) ||
                file.size <= 0 ||
                !/^[0-9a-f]{64}$/.test(file.sha256 || "")
            ) {
                throw new Error(`${step.partition}: invalid image file entry.`);
            }
        }
    }
    return entry;
}

/**
 * Real WebUSB transport adapter wrapping `USBDevice`.
 */
class WebUsbTransport {
    constructor(usbDevice) {
        this.isHardware = true;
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

    /**
     * Demo and test entry point. On real hardware only installFromManifest() may write,
     * so a page can never flash sample bytes, an untested image or the wrong slot.
     */
    async flashVerifiedPartition(partition, imageBytes, expectedSha256, onProgress = () => {}) {
        if (this.transport.isHardware) {
            throw new Error("Refusing to flash a real phone without a hardware-tested release manifest.");
        }
        return this._flash(partition, imageBytes, expectedSha256, onProgress);
    }

    /**
     * Read-only check that this release can be installed on this phone. Run it before
     * unlockBootloader() too, because unlocking already erases the phone.
     */
    async preflight(manifest) {
        const product = await this.getVar("product");
        const entry = validateManifestEntry(manifest, product);
        if ((await this.getVar("battery-soc-ok")).toLowerCase() !== "yes") {
            throw new Error("The battery is too low to flash safely.");
        }
        const bootloader = await this.getVar("version-bootloader");
        if (!entry.bootloaders.includes(bootloader)) {
            throw new Error(`Bootloader ${bootloader} has not been tested with this release.`);
        }
        if ((await this.getVar("current-slot")) !== "a") {
            throw new Error("Android must be running from slot a, because this release overwrites slot b.");
        }
        if ((await this.getVar("slot-unbootable:a")).toLowerCase() !== "no") {
            throw new Error("Slot a cannot boot, so there would be no way back. Restore Android to slot a first.");
        }
        // An Android update that is still merging can keep part of slot a in userdata, which the
        // install erases. Bootloaders that don't know this variable answer FAIL.
        const update = await this.getVar("snapshot-update-status").catch(() => "none");
        if (update.toLowerCase() !== "none") {
            throw new Error("An Android update is still finishing. Start Android, let it finish, then try again.");
        }
        const maxDownload = Number(await this.getVar("max-download-size"));
        const files = entry.steps.flatMap((step) => step.files);
        if (!(maxDownload > 0) || files.some((file) => file.size > maxDownload)) {
            throw new Error("An image part is larger than this phone accepts in one transfer.");
        }
        const unlocked = (await this.getVar("unlocked")).toLowerCase() === "yes";
        return { product, entry, files, unlocked };
    }

    /**
     * Installs one device's images from a release manifest (schema 2.0.0).
     *
     * fetchAsset(name) must resolve to the asset's bytes. Everything that can be checked is
     * checked before the first write, and the boot images are all fetched and verified first.
     */
    async installFromManifest(manifest, fetchAsset, { onProgress = () => {}, confirmErase = false } = {}) {
        if (confirmErase !== true) {
            throw new Error("The owner must confirm that the phone will be erased.");
        }
        const { product, entry, files, unlocked } = await this.preflight(manifest);
        if (!unlocked) {
            throw new Error("The bootloader is locked.");
        }

        const total = files.reduce((sum, file) => sum + file.size, 0);
        const load = async (file) => {
            const bytes = await fetchAsset(file.name);
            if (bytes.byteLength !== file.size) {
                throw new Error(`${file.name}: expected ${file.size} bytes, got ${bytes.byteLength}`);
            }
            await verifyArtifactSha256(file.name, bytes, file.sha256);
            return bytes;
        };
        const bootImages = new Map();
        for (const step of entry.steps) {
            if (step.partition === "userdata") continue;
            for (const file of step.files) bootImages.set(file.name, await load(file));
        }

        let done = 0;
        for (const step of entry.steps) {
            for (const file of step.files) {
                const bytes = bootImages.get(file.name) || (await load(file));
                await this._flash(step.partition, bytes, file.sha256, (sent) => onProgress(done + sent, total));
                done += file.size;
            }
        }
        await this.sendCommand("set_active:b");
        await this.reboot();
        return { product, tag: manifest.tag };
    }

    async _flash(partition, imageBytes, expectedSha256, onProgress = () => {}) {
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
        // Releases are not signed for a relocked bootloader: locking could leave the phone unbootable.
        if (this.transport.isHardware) {
            throw new Error("Relocking is disabled: this release is not signed for a locked bootloader.");
        }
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
    constructor(product = "raven", unlocked = false, vars = {}) {
        this.vars = {
            "battery-soc-ok": "yes",
            "version-bootloader": "simulated",
            "slot-unbootable:a": "no",
            "current-slot": "a",
            "max-download-size": "0x10000000",
            ...vars,
        };
        this.commands = [];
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
        this.commands.push(cmd);
        if (cmd === "getvar:product") this._push(`OKAY${this.product}`);
        else if (cmd === "getvar:unlocked") this._push(`OKAY${this.unlocked ? "yes" : "no"}`);
        else if (cmd.startsWith("getvar:") && Object.hasOwn(this.vars, cmd.slice(7))) this._push(`OKAY${this.vars[cmd.slice(7)]}`);
        else if (cmd === "set_active:b") this._push("OKAY");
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
    validateManifestEntry,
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
