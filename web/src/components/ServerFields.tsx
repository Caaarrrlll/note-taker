import { useId, useState } from "react";

import type { ServerSettings } from "../api";

export const DEFAULT_PORTS: Record<ServerSettings["engine"], number> = { postgres: 5432, mariadb: 3306 };

const NAME_CHAR = /^[A-Za-z0-9_-]$/;

function describeChar(c: string): string {
  if (c === " ") return "space";
  if (c === "	") return "tab";
  return `"${c}"`;
}

/**
 * What's wrong with a database name, or null if it's fine. Same rules as the
 * backend (`validate_database_name`): letters, digits, - and _, starting with a
 * letter or _, at most 63 characters.
 */
export function databaseNameProblem(name: string): string | null {
  if (!name) return "Enter a database name.";
  const bad = [...new Set([...name].filter((c) => !NAME_CHAR.test(c)))];
  if (bad.length) {
    return `Not allowed: ${bad.map(describeChar).join(", ")} — use only letters (A–Z, no accents), digits, - and _.`;
  }
  if (/^[0-9-]/.test(name)) return "Start with a letter or _ (not a digit or -).";
  if (name.length > 63) return `Too long: ${name.length} characters, the maximum is 63.`;
  return null;
}

/** Password field with a show/hide toggle. */
export function PasswordInput({
  value,
  onChange,
  placeholder,
  autoComplete = "new-password",
}: {
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  autoComplete?: string;
}) {
  const [visible, setVisible] = useState(false);
  return (
    <span className="password-input">
      <input
        type={visible ? "text" : "password"}
        value={value}
        placeholder={placeholder}
        autoComplete={autoComplete}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
      />
      <button
        type="button"
        className="icon-button"
        aria-label={visible ? "Hide password" : "Show password"}
        aria-pressed={visible}
        title={visible ? "Hide password" : "Show password"}
        onClick={() => setVisible((v) => !v)}
      >
        {visible ? <EyeOffIcon /> : <EyeIcon />}
      </button>
    </span>
  );
}

interface ServerFieldsProps {
  settings: ServerSettings;
  onChange: (settings: ServerSettings) => void;
  password: string;
  onPasswordChange: (password: string) => void;
  /** Editing an existing space: an empty password keeps the saved one. */
  passwordSaved: boolean;
}

/** Engine, host, port, database, user and password of a database server. */
export function ServerFields({ settings, onChange, password, onPasswordChange, passwordSaved }: ServerFieldsProps) {
  const id = useId();
  // Only complain once something is typed; an empty field just shows the placeholder.
  const nameProblem = settings.database ? databaseNameProblem(settings.database) : null;
  const set = <K extends keyof ServerSettings>(key: K, value: ServerSettings[K]) => onChange({ ...settings, [key]: value });

  const changeEngine = (engine: ServerSettings["engine"]) => {
    // Follow the engine's default port unless a custom port was typed.
    const port = settings.port === DEFAULT_PORTS[settings.engine] ? DEFAULT_PORTS[engine] : settings.port;
    onChange({ ...settings, engine, port });
  };

  return (
    <div className="server-fields">
      <label className="field" htmlFor={`${id}-engine`}>
        <span>Server type</span>
        <select
          id={`${id}-engine`}
          value={settings.engine}
          onChange={(e) => changeEngine(e.target.value as ServerSettings["engine"])}
        >
          <option value="postgres">PostgreSQL</option>
          <option value="mariadb">MariaDB / MySQL</option>
        </select>
      </label>

      <div className="field-row">
        <label className="field grow">
          <span>Host</span>
          <input
            value={settings.host}
            placeholder="<server-ip> or hostname"
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => set("host", e.target.value)}
          />
        </label>
        <label className="field port">
          <span>Port</span>
          <input
            type="number"
            min={1}
            max={65535}
            value={settings.port || ""}
            onChange={(e) => set("port", Number(e.target.value) || 0)}
          />
        </label>
      </div>

      {/^\s*https?:\/\//i.test(settings.host) && (
        <p className="field-warning" role="alert">
          That's a web address. This form talks to PostgreSQL or MariaDB directly (host name or IP only). To reach
          your notes over the internet through a Note Taker server, use "Note Taker server" storage, or "Move to Note
          Taker server…" on an existing space.
        </p>
      )}

      <label className="field">
        <span>Database name</span>
        <input
          value={settings.database}
          placeholder="surname-firstname-notes-db"
          spellCheck={false}
          autoComplete="off"
          maxLength={63}
          aria-invalid={nameProblem ? true : undefined}
          aria-describedby={`${id}-db-help`}
          onChange={(e) => set("database", e.target.value)}
        />
      </label>
      {nameProblem ? (
        <p id={`${id}-db-help`} className="field-warning" role="alert">
          {nameProblem}
        </p>
      ) : (
        <p id={`${id}-db-help`} className="hint">
          Pick a name that is yours alone on this server, e.g. surname-firstname-notes-db. Letters, digits, - and _.
        </p>
      )}

      <div className="field-row">
        <label className="field grow">
          <span>User</span>
          <input
            value={settings.username}
            spellCheck={false}
            autoComplete="username"
            onChange={(e) => set("username", e.target.value)}
          />
        </label>
        <label className="field grow">
          <span>Password</span>
          <PasswordInput
            value={password}
            onChange={onPasswordChange}
            placeholder={passwordSaved ? "Saved; type to change" : ""}
          />
        </label>
      </div>
      <p className="hint">
        User and password are a <strong>database login</strong> that must already exist on the server, not your
        Note Taker web account. Ask the server's admin for one, or create it yourself (PostgreSQL: CREATE ROLE …
        LOGIN PASSWORD …; MariaDB: CREATE USER …). The password is kept in your system's keychain, not in the app's
        settings file.
      </p>
    </div>
  );
}

const iconProps = { width: 16, height: 16, viewBox: "0 0 16 16", fill: "none", stroke: "currentColor", strokeWidth: 1.5 };

function EyeIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M1.5 8s2.4-4.5 6.5-4.5S14.5 8 14.5 8s-2.4 4.5-6.5 4.5S1.5 8 1.5 8z" strokeLinejoin="round" />
      <circle cx="8" cy="8" r="2" />
    </svg>
  );
}

function EyeOffIcon() {
  return (
    <svg {...iconProps} aria-hidden="true">
      <path d="M2 2l12 12M6.6 3.7A6.9 6.9 0 0 1 8 3.5c4.1 0 6.5 4.5 6.5 4.5a11 11 0 0 1-1.9 2.4M10.1 11.9A6 6 0 0 1 8 12.5C3.9 12.5 1.5 8 1.5 8a11 11 0 0 1 2.4-2.8" strokeLinecap="round" />
      <path d="M6.6 6.6a2 2 0 0 0 2.8 2.8" strokeLinecap="round" />
    </svg>
  );
}
