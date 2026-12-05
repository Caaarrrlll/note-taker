import { Fragment, useEffect, useMemo, useRef, useState } from "react";

import { errorMessage, type Doc, type SearchResult, type SpaceApi } from "../api";

interface SearchDialogProps {
  api: SpaceApi;
  workspaceId: string;
  /** The space's pages, to show where each result sits in the tree. */
  docs: Doc[];
  onOpen: (id: string) => void;
  onClose: () => void;
}

/** Search the space's pages by title and text (Ctrl+K). */
export function SearchDialog({ api, workspaceId, docs, onOpen, onClose }: SearchDialogProps) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchResult[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [active, setActive] = useState(0);
  const latest = useRef(0);
  const list = useRef<HTMLUListElement>(null);

  // Search 200 ms after typing stops; answers to older queries are ignored.
  useEffect(() => {
    const words = query.trim();
    if (!words) {
      setResults(null);
      return;
    }
    const request = ++latest.current;
    const timer = window.setTimeout(async () => {
      try {
        const found = await api.searchDocuments(workspaceId, words);
        if (request !== latest.current) return;
        setResults(found);
        setError(null);
        setActive(0);
      } catch (e) {
        if (request === latest.current) setError(errorMessage(e));
      }
    }, 200);
    return () => window.clearTimeout(timer);
  }, [api, workspaceId, query]);

  useEffect(() => {
    list.current?.querySelector(".search-result.active")?.scrollIntoView({ block: "nearest" });
  }, [active]);

  const byId = useMemo(() => new Map(docs.map((d) => [d.id, d])), [docs]);
  /** "Parent / Grandparent" above the result's title. */
  const path = (doc: Doc) => {
    const parts: string[] = [];
    for (let p = doc.parentId && byId.get(doc.parentId); p && parts.length < 4; p = p.parentId && byId.get(p.parentId)) {
      parts.unshift(p.title || "Untitled");
    }
    return parts.join(" / ");
  };
  const terms = query.trim().split(/\s+/).filter(Boolean);

  const open = (id: string) => {
    onOpen(id);
    onClose();
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    const count = results?.length ?? 0;
    if (e.key === "Escape") {
      onClose();
    } else if (e.key === "ArrowDown" && count) {
      e.preventDefault();
      setActive((i) => (i + 1) % count);
    } else if (e.key === "ArrowUp" && count) {
      e.preventDefault();
      setActive((i) => (i - 1 + count) % count);
    } else if (e.key === "Enter" && results?.[active]) {
      e.preventDefault();
      open(results[active].document.id);
    }
  };

  return (
    <div className="overlay search-overlay" onMouseDown={onClose}>
      <section
        className="search-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Search pages"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <input
          className="search-input"
          type="text"
          enterKeyHint="search"
          placeholder="Search pages…"
          aria-label="Search pages"
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={onKeyDown}
        />
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        {results && results.length === 0 && <p className="search-empty">No pages found.</p>}
        {results && results.length > 0 && (
          <ul className="search-results" ref={list} role="listbox" aria-label="Results">
            {results.map((r, i) => (
              <li
                key={r.document.id}
                className={`search-result${i === active ? " active" : ""}`}
                role="option"
                aria-selected={i === active}
                onMouseEnter={() => setActive(i)}
                onClick={() => open(r.document.id)}
              >
                {path(r.document) && <span className="search-path">{path(r.document)}</span>}
                <span className="search-title">
                  <Highlight text={r.document.title || "Untitled"} terms={terms} />
                </span>
                {r.snippet && (
                  <span className="search-snippet">
                    <Highlight text={r.snippet} terms={terms} />
                  </span>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

/** `text` with every occurrence of the search words marked. */
function Highlight({ text, terms }: { text: string; terms: string[] }) {
  if (!terms.length) return <>{text}</>;
  const escaped = terms.map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const parts = text.split(new RegExp(`(${escaped.join("|")})`, "gi"));
  return (
    <>
      {parts.map((part, i) => (i % 2 ? <mark key={i}>{part}</mark> : <Fragment key={i}>{part}</Fragment>))}
    </>
  );
}
