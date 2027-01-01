const TOKEN_KEY = "ekifo.token";
const TOKEN_FRAGMENT = "#token=";
const REQUEST_TIMEOUT = 408;
const SERVER_ERROR = 500;
const TIMEOUT_MS = 15_000;
export class Disconnected extends Error {
    reason;
    constructor(reason) {
        super(reason);
        this.reason = reason;
    }
}
export class Refused extends Error {
}
export function takeToken() {
    if (location.hash.startsWith(TOKEN_FRAGMENT)) {
        sessionStorage.setItem(TOKEN_KEY, location.hash.slice(TOKEN_FRAGMENT.length));
    }
    if (location.hash !== "") {
        history.replaceState(null, "", location.pathname);
    }
}
export function atParams(at) {
    return { valid_at: at.valid_at_us, known_at: at.known_at_seq, evaluated_at: at.evaluated_at_us };
}
export async function ask(endpoint, params = {}, signal) {
    const query = new URLSearchParams();
    for (const [key, value] of Object.entries(params)) {
        if (value !== undefined)
            query.set(key, String(value));
    }
    const timeout = AbortSignal.timeout(TIMEOUT_MS);
    let response;
    let body;
    try {
        response = await fetch(`/api/${endpoint}?${query}`, {
            headers: { Authorization: `Bearer ${sessionStorage.getItem(TOKEN_KEY) ?? ""}` },
            signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
        });
        body = await response.json();
    }
    catch (error) {
        if (signal?.aborted)
            throw error;
        throw new Disconnected("unreachable");
    }
    if (response.status === 401)
        throw new Disconnected("token");
    if (response.status >= SERVER_ERROR || response.status === REQUEST_TIMEOUT) {
        throw new Disconnected("unavailable");
    }
    if (!response.ok) {
        const refusal = body;
        throw new Refused(refusal.error?.message ?? `status ${response.status}`);
    }
    return body;
}
