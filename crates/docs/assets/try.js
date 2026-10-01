// Try-it and sign-in. The token stays in sessionStorage and is sent only to
// the API, never to a /docs route.

document.addEventListener("click", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    if (!target) {
        return;
    }
    const send = target.closest("[data-docs-send]");
    if (send) {
        event.preventDefault();
        void sendCall(send);
        return;
    }
    const signInButton = target.closest("[data-docs-signin]");
    if (signInButton) {
        event.preventDefault();
        void signInWithPassword();
        return;
    }
    const forget = target.closest("[data-docs-forget]");
    if (forget) {
        event.preventDefault();
        forgetToken();
    }
});

function formatBody(text) {
    const trimmed = text.trim();
    if (!trimmed) {
        return text;
    }
    try {
        return JSON.stringify(JSON.parse(trimmed), null, 2);
    } catch (_err) {
        return text;
    }
}

function forgetToken() {
    sessionStorage.removeItem("charter.docs.token");
    document.documentElement.dataset.docsToken = "";
}

async function signInWithPassword() {
    const emailEl = document.getElementById("docs-email");
    const passwordEl = document.getElementById("docs-password");
    const errorEl = document.getElementById("docs-login-error");
    const email = emailEl ? emailEl.value : "";
    const password = passwordEl ? passwordEl.value : "";
    if (errorEl) {
        errorEl.hidden = true;
    }
    try {
        const response = await fetch("/api/auth/token", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ email, password }),
        });
        const text = await response.text();
        let token = "";
        try {
            const body = JSON.parse(text);
            token = (body.meta && body.meta.token) || "";
        } catch (_err) {
            token = "";
        }
        if (!response.ok || !token) {
            if (errorEl) {
                errorEl.hidden = false;
            }
            return;
        }
        sessionStorage.setItem("charter.docs.token", token);
        document.documentElement.dataset.docsToken = "1";
        if (passwordEl) {
            passwordEl.value = "";
        }
        const close = document.getElementById("docs-close-signin");
        if (close) {
            close.click();
        }
    } catch (_err) {
        if (errorEl) {
            errorEl.hidden = false;
        }
    }
}

async function sendCall(button) {
    const form = button.closest("[data-docs-try]");
    if (!form) {
        return;
    }
    const errorBox = form.querySelector("[data-docs-error]");
    const errorText = form.querySelector("[data-docs-error-text]");
    const result = form.querySelector("[data-docs-result]");
    const statusEl = form.querySelector("[data-docs-status]");
    const bodyEl = form.querySelector("[data-docs-body]");
    const busy = form.querySelector("[data-docs-busy]");
    const showError = (message) => {
        if (errorText) {
            errorText.textContent = message;
        }
        if (errorBox) {
            errorBox.hidden = false;
        }
        if (result) {
            result.hidden = true;
        }
    };
    if (errorBox) {
        errorBox.hidden = true;
    }
    if (busy) {
        busy.hidden = false;
    }
    button.disabled = true;
    try {
        const token = sessionStorage.getItem("charter.docs.token") || "";
        if (form.getAttribute("data-auth") === "bearer" && !token) {
            showError("Sign in to send this request. The token stays in this tab.");
            return;
        }
        const fields = {};
        for (const el of form.elements) {
            // `hidden` leaves a control in form.elements. Disabled controls,
            // including those inside a disabled fieldset, are not posted.
            if (!el.name || el.disabled) {
                continue;
            }
            if (el.type === "checkbox") {
                fields[el.name] = el.checked ? "true" : "false";
            } else if (el.value !== "" || el.required) {
                fields[el.name] = el.value;
            }
        }
        const preparedResponse = await fetch("/docs/prepare", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify([
                form.getAttribute("data-method") || "",
                form.getAttribute("data-path") || "",
                JSON.stringify(fields),
            ]),
        });
        const payload = await preparedResponse.json();
        const prepared = typeof payload === "string" ? JSON.parse(payload) : payload;
        if (!prepared || prepared.ok !== true) {
            showError((prepared && prepared.error) || "Could not prepare the call.");
            return;
        }
        const headers = {};
        if (token) {
            headers.Authorization = "Bearer " + token;
        }
        if (prepared.content_type) {
            headers["Content-Type"] = prepared.content_type;
        }
        const init = { method: prepared.method, headers };
        if (prepared.body && prepared.method !== "GET" && prepared.method !== "HEAD") {
            init.body = prepared.body;
        }
        const api = await fetch(prepared.path, init);
        const text = await api.text();
        if (statusEl) {
            statusEl.textContent = String(api.status);
        }
        if (bodyEl) {
            bodyEl.textContent = formatBody(text);
        }
        if (result) {
            result.hidden = false;
        }
    } catch (err) {
        showError(err && err.message ? err.message : "The request failed.");
    } finally {
        if (busy) {
            busy.hidden = true;
        }
        button.disabled = false;
    }
}
