import { useEffect, useId, useMemo, useRef, useState } from "react";
import {
  commands,
  type ConnectionKind,
  type ContainerEntry,
  type KubePodEntry,
  type OpenIn,
  type SshHostEntry,
} from "../../lib/bindings";
import { safe, tryRun } from "../../lib/ipc";
import { usePreferences } from "../../lib/preferences";
import { useRuntimeState } from "../../lib/runtimeState";
import { CommonDialogProps, ModalDataOf } from "./ModalContent";
import {
  useAsyncAction,
  useSaveFlash,
  DialogShell,
  DialogHeader,
  DialogBody,
  DialogFooter,
  DialogError,
  DialogSubmitButton,
  DialogSaveButton,
  DialogTabs,
  dialogTabId,
  Field,
  fieldHintId,
  CheckboxField,
  MountLogView,
  ProfileNameField,
} from "./primitives";
import styles from "./ConnectRemote.module.scss";

type ConnectRemoteProps = CommonDialogProps &
  ModalDataOf<"connect_remote"> & {
    /// Live connect/bootstrap transcript of the mount in flight
    /// (pane-scoped mounts only; window connects log into the new
    /// window's connection screen).
    mountLog?: string[];
  };

type TransportTag = "ssh" | "docker" | "podman" | "kube" | "custom";

// Form fields are kept flat (one shape per transport) rather than as a tagged
// union so that switching transport types preserves user input.
type FormState = {
  transport: TransportTag;
  // SSH
  sshHost: string;
  sshForwardAgent: boolean;
  sshLoginShell: boolean;
  // Docker / Podman
  containerName: string;
  containerUser: string;
  bootstrapless: boolean;
  // Kubernetes
  kubeContext: string;
  kubeNamespace: string;
  kubePod: string;
  kubeContainer: string;
  // Custom
  customCommand: string;
  customSkipBootstrap: boolean;
  // Session scope
  openIn: OpenIn;
  // Profile name: auto-derived from the target until the user touches it.
  nameEdited: boolean;
  connectionName: string;
  hostAccess: boolean;
};

function initialForm(
  initial: ConnectionKind,
  defaultOpenIn: OpenIn,
): FormState {
  const base: FormState = {
    transport: "ssh",
    sshHost: "",
    sshForwardAgent: false,
    // Matches what a bare `ssh host` gives you; off only for hosts whose
    // profile misbehaves under a non-interactive shell.
    sshLoginShell: true,
    containerName: "",
    containerUser: "",
    // Docker/Podman containers are typically local — bootstrapless is faster
    // and works for sh-less images. Users opt back into the sh-bootstrap path
    // for cached re-connects.
    bootstrapless: true,
    kubeContext: "",
    kubeNamespace: "",
    kubePod: "",
    kubeContainer: "",
    customCommand: "",
    customSkipBootstrap: false,
    openIn: defaultOpenIn,
    nameEdited: false,
    connectionName: "",
    hostAccess: true,
  };
  switch (initial.type) {
    case "ssh":
      return {
        ...base,
        transport: "ssh",
        sshHost: initial.host,
        sshForwardAgent: !!initial.forward_agent,
        // Defaults on, so an absent field means enabled — not `!!`.
        sshLoginShell: initial.login_shell ?? true,
      };
    case "docker":
      return {
        ...base,
        transport: "docker",
        containerName: initial.container,
        containerUser: initial.user ?? "",
        bootstrapless: !!initial.bootstrapless,
      };
    case "podman":
      return {
        ...base,
        transport: "podman",
        containerName: initial.container,
        containerUser: initial.user ?? "",
        bootstrapless: !!initial.bootstrapless,
      };
    case "kube":
      return {
        ...base,
        transport: "kube",
        kubeContext: initial.context ?? "",
        kubeNamespace: initial.namespace ?? "",
        kubePod: initial.pod,
        kubeContainer: initial.container ?? "",
      };
    case "custom":
      return {
        ...base,
        transport: "custom",
        customCommand: initial.command,
        customSkipBootstrap: !!initial.skip_bootstrap,
      };
    default:
      return base;
  }
}

function buildKind(form: FormState): ConnectionKind | string {
  switch (form.transport) {
    case "ssh":
      if (!form.sshHost.trim()) return "Host is required";
      return {
        type: "ssh",
        host: form.sshHost.trim(),
        forward_agent: form.sshForwardAgent,
        login_shell: form.sshLoginShell,
      };
    case "docker":
      if (!form.containerName.trim()) return "Container is required";
      return {
        type: "docker",
        container: form.containerName.trim(),
        user: form.containerUser.trim() || null,
        bootstrapless: form.bootstrapless,
      };
    case "podman":
      if (!form.containerName.trim()) return "Container is required";
      return {
        type: "podman",
        container: form.containerName.trim(),
        user: form.containerUser.trim() || null,
        bootstrapless: form.bootstrapless,
      };
    case "kube":
      if (!form.kubePod.trim()) return "Pod is required";
      return {
        type: "kube",
        context: form.kubeContext.trim() || null,
        namespace: form.kubeNamespace.trim() || null,
        pod: form.kubePod.trim(),
        container: form.kubeContainer.trim() || null,
      };
    case "custom": {
      const cmd = form.customCommand.trim();
      if (!cmd) return "Command is required";
      return {
        type: "custom",
        command: cmd,
        skip_bootstrap: form.customSkipBootstrap,
      };
    }
  }
}

function defaultProfileName(form: FormState): string {
  switch (form.transport) {
    case "ssh":
      return form.sshHost;
    case "docker":
      return `docker:${form.containerName}`;
    case "podman":
      return `podman:${form.containerName}`;
    case "kube":
      return `kube:${form.kubeNamespace || ""}${form.kubeNamespace ? "/" : ""}${form.kubePod}`;
    case "custom":
      return form.customCommand.split(/\s+/)[0] ?? "custom";
  }
}

const HOST_ACCESS_HINT =
  "Let this session reach this host: your files, and from its terminals (newt cmd) the clipboard and Newt's commands. Only for machines you trust.";

const OPEN_IN_HINT =
  "Checked: open a full remote session in a new window. Unchecked: mount the target's filesystem in the active pane — the connection is made by the current session, with its ssh/docker/kubectl, credentials, and network.";

export default function ConnectRemote({
  initial,
  default_open_in,
  edit,
  connect_on_open,
  cancel,
  context,
  mountLog,
}: ConnectRemoteProps) {
  const preferences = usePreferences();
  const runtimeState = useRuntimeState();
  // Consent is given in Settings; until then the checkbox stays off.
  const hostAccessAllowed =
    !!preferences?.settings.behavior?.allow_remote_host_access;
  const [form, setForm] = useState<FormState>(() => {
    const f = initialForm(initial, default_open_in);
    f.connectionName = edit?.name ?? defaultProfileName(f);
    f.nameEdited = !!edit;
    f.hostAccess =
      edit?.host_access ?? runtimeState?.connect?.host_access ?? true;
    return f;
  });
  const firstInputRef = useRef<HTMLInputElement>(null);
  const panelId = useId();

  function update<K extends keyof FormState>(key: K, value: FormState[K]) {
    setForm((f) => {
      const next = { ...f, [key]: value };
      if (!f.nameEdited) {
        next.connectionName = defaultProfileName(next);
      }
      return next;
    });
  }

  // Re-focus the first input when the user switches transport. Keyboard users
  // expect the dialog to keep them in the active field, not bouncing to body
  // — except while they move along the tabs from the keyboard, where focus
  // stays on the tab.
  useEffect(() => {
    const active = document.activeElement;
    if (
      active?.getAttribute("role") === "tab" &&
      active.matches(":focus-visible")
    ) {
      return;
    }
    firstInputRef.current?.focus();
  }, [form.transport]);

  // Save updates in place once the form has an identity: the edited
  // profile's, or the one minted by the first Save.
  const [savedId, setSavedId] = useState<string | null>(edit?.id ?? null);
  const [savedFlash, flashSaved] = useSaveFlash();
  // The profile-name row is hidden until save-intent; editing a saved
  // profile pins it open.
  const [saveIntent, setSaveIntent] = useState(false);
  const nameRevealed = !!edit || saveIntent;
  // While the name row is focused, Enter means Save — the button emphasis
  // follows.
  const [nameFocused, setNameFocused] = useState(false);
  const nameRef = useRef<HTMLInputElement>(null);

  // Success closes the modal backend-side (window spawn and pane mount
  // both do); failure keeps the dialog open with the error.
  const connecting = useAsyncAction(async () => {
    const kind = buildKind(form);
    if (typeof kind === "string") return kind;
    if (hostAccessAllowed && form.openIn === "window") {
      safe(
        commands.updateRuntimeState("connect", {
          host_access: form.hostAccess,
        }),
      );
    }
    return tryRun(
      commands.connectTarget(
        context?.pane_handle ?? 0,
        kind,
        form.openIn,
        hostAccessAllowed && form.hostAccess,
      ),
    );
  });

  const saving = useAsyncAction(async () => {
    const kind = buildKind(form);
    if (typeof kind === "string") return kind;
    const name = form.connectionName.trim();
    if (!name) return "Profile name is required";
    const id = savedId ?? name.toLowerCase().replace(/[^a-z0-9]+/g, "-");
    const err = await tryRun(
      commands.cmdSaveConnection(
        {
          id,
          name,
          open_in: form.openIn,
          // Only what the checkbox could show; otherwise the profile keeps
          // its own.
          host_access:
            hostAccessAllowed && form.openIn === "window"
              ? form.hostAccess
              : (edit?.host_access ?? null),
          ...kind,
        },
        null,
      ),
    );
    if (err) return err;
    setSavedId(id);
    flashSaved();
    return null;
  });

  const pending = connecting.pending || saving.pending;

  // The per-transport primary target (host, container, pod, command) must be
  // filled in before Save/Connect make sense.
  const canSubmit = typeof buildKind(form) !== "string";

  // First Save… reveals the name row (focused, preselected); once visible,
  // Save persists.
  const onSaveAction = () => {
    if (!canSubmit) return;
    if (!nameRevealed) {
      setSaveIntent(true);
      return;
    }
    if (!pending) saving.run();
  };

  useEffect(() => {
    if (saveIntent) {
      nameRef.current?.focus();
      nameRef.current?.select();
    }
  }, [saveIntent]);

  const dismissSave = () => {
    setSaveIntent(false);
    firstInputRef.current?.focus();
  };

  function onSubmit(e: React.FormEvent<HTMLFormElement>) {
    e.preventDefault();
    connecting.run();
  }

  // Activation flow: the dialog doubles as the connection-progress surface.
  // Submit immediately; on failure it stays open, prefilled, for a retry.
  useEffect(() => {
    if (connect_on_open) connecting.run();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const TABS: { tag: TransportTag; label: string }[] = [
    { tag: "ssh", label: "SSH" },
    { tag: "docker", label: "Docker" },
    { tag: "podman", label: "Podman" },
    { tag: "kube", label: "Kubernetes" },
    { tag: "custom", label: "Custom" },
  ];

  return (
    <DialogShell onSubmit={onSubmit} onSave={onSaveAction}>
      <DialogHeader title={edit ? `Connect — ${edit.name}` : "Connect"} />
      <DialogBody>
        <DialogTabs
          tabs={TABS.map((t) => ({ value: t.tag, label: t.label }))}
          value={form.transport}
          onChange={(tag) => update("transport", tag)}
          disabled={pending}
          label="Transport"
          panelId={panelId}
        />
        <div
          id={panelId}
          role="tabpanel"
          aria-labelledby={dialogTabId(panelId, form.transport)}
          className={
            form.transport === "custom" ? styles.layoutCompact : styles.layout
          }
        >
          <div className={styles.formColumn}>
            {form.transport === "ssh" && (
              <SshFormFields
                form={form}
                update={update}
                pending={pending}
                firstInputRef={firstInputRef}
              />
            )}
            {(form.transport === "docker" || form.transport === "podman") && (
              <ContainerFormFields
                form={form}
                update={update}
                pending={pending}
                firstInputRef={firstInputRef}
                engine={form.transport}
              />
            )}
            {form.transport === "kube" && (
              <KubeFormFields
                form={form}
                update={update}
                pending={pending}
                firstInputRef={firstInputRef}
              />
            )}
            {form.transport === "custom" && (
              <CustomFormFields
                form={form}
                update={update}
                pending={pending}
                firstInputRef={firstInputRef}
              />
            )}

            {form.openIn === "window" && (
              <div className={styles.hostAccessRow}>
                <CheckboxField
                  label="Allow access to this host"
                  title={HOST_ACCESS_HINT}
                  checked={hostAccessAllowed && form.hostAccess}
                  onChange={(v) => update("hostAccess", v)}
                  disabled={pending || !hostAccessAllowed}
                />
                {!hostAccessAllowed && (
                  <button
                    type="button"
                    className={styles.lockButton}
                    title="Not allowed in Settings. Open the setting"
                    aria-label="Allow in Settings"
                    onClick={() =>
                      safe(commands.openSettingsAt("Access to This Host"))
                    }
                  >
                    {"\u{f033e}"}
                  </button>
                )}
              </div>
            )}

            <ProfileNameField
              value={form.connectionName}
              onChange={(v) =>
                setForm((f) => ({ ...f, connectionName: v, nameEdited: true }))
              }
              visible={nameRevealed}
              onSave={onSaveAction}
              onDismiss={edit ? undefined : dismissSave}
              onFocusChange={setNameFocused}
              disabled={pending}
              inputRef={nameRef}
            />
            <MountLogView
              lines={mountLog}
              visible={connecting.pending && form.openIn === "pane"}
            />
            <DialogError error={connecting.error ?? saving.error} />
          </div>

          {form.transport !== "custom" && (
            <div className={styles.listColumn}>
              <DiscoveryPanel
                transport={form.transport}
                form={form}
                setForm={setForm}
                defaultProfileName={defaultProfileName}
              />
            </div>
          )}
        </div>
      </DialogBody>
      <DialogFooter
        onCancel={cancel}
        cancelDisabled={pending}
        start={
          <label className={styles.openInLabel} title={OPEN_IN_HINT}>
            <input
              type="checkbox"
              title={OPEN_IN_HINT}
              checked={form.openIn === "window"}
              onChange={(e) =>
                update("openIn", e.target.checked ? "window" : "pane")
              }
              disabled={pending}
            />
            Open as a new session
          </label>
        }
      >
        <DialogSaveButton
          pending={saving.pending}
          saved={savedFlash}
          disabled={connecting.pending || !canSubmit}
          label={nameRevealed ? "Save" : "Save…"}
          variant={nameFocused ? "suggested" : "normal"}
          onClick={onSaveAction}
        />
        <DialogSubmitButton
          pending={connecting.pending}
          pendingLabel="Connecting…"
          disabled={saving.pending || !canSubmit}
          variant={nameFocused ? "normal" : "suggested"}
        >
          Connect
        </DialogSubmitButton>
      </DialogFooter>
    </DialogShell>
  );
}

// --- Form fields (left column) --------------------------------------------

type FieldProps = {
  form: FormState;
  update: <K extends keyof FormState>(key: K, value: FormState[K]) => void;
  pending: boolean;
  firstInputRef: React.RefObject<HTMLInputElement | null>;
};

function SshFormFields({ form, update, pending, firstInputRef }: FieldProps) {
  return (
    <>
      <Field label="Host (user@host)" htmlFor="ssh-host">
        <input
          ref={firstInputRef}
          id="ssh-host"
          type="text"
          aria-required
          value={form.sshHost}
          onChange={(e) => update("sshHost", e.target.value)}
          disabled={pending}
        />
      </Field>
      <CheckboxField
        label={
          <>
            Forward SSH agent (<code>-A</code>)
          </>
        }
        checked={form.sshForwardAgent}
        onChange={(checked) => update("sshForwardAgent", checked)}
        disabled={pending}
      />
      <CheckboxField
        label={
          <>
            Login shell (<code>-l</code>)
          </>
        }
        checked={form.sshLoginShell}
        onChange={(checked) => update("sshLoginShell", checked)}
        disabled={pending}
      />
    </>
  );
}

function ContainerFormFields({
  form,
  update,
  pending,
  firstInputRef,
  engine,
}: FieldProps & { engine: "docker" | "podman" }) {
  return (
    <>
      <Field label="Container" htmlFor="ctr-name">
        <input
          ref={firstInputRef}
          id="ctr-name"
          type="text"
          aria-required
          value={form.containerName}
          onChange={(e) => update("containerName", e.target.value)}
          disabled={pending}
        />
      </Field>
      <Field label="User (optional)" htmlFor="ctr-user">
        <input
          id="ctr-user"
          type="text"
          value={form.containerUser}
          onChange={(e) => update("containerUser", e.target.value)}
          disabled={pending}
        />
      </Field>
      <CheckboxField
        label={`Bootstrapless (use ${engine} cp; for containers without sh)`}
        checked={form.bootstrapless}
        onChange={(checked) => update("bootstrapless", checked)}
        disabled={pending}
      />
    </>
  );
}

function KubeFormFields({ form, update, pending, firstInputRef }: FieldProps) {
  return (
    <>
      <Field label="Context (optional)" htmlFor="kube-ctx">
        <input
          id="kube-ctx"
          type="text"
          value={form.kubeContext}
          onChange={(e) => update("kubeContext", e.target.value)}
          disabled={pending}
        />
      </Field>
      <Field label="Namespace (optional)" htmlFor="kube-ns">
        <input
          id="kube-ns"
          type="text"
          value={form.kubeNamespace}
          onChange={(e) => update("kubeNamespace", e.target.value)}
          disabled={pending}
        />
      </Field>
      <Field label="Pod" htmlFor="kube-pod">
        <input
          ref={firstInputRef}
          id="kube-pod"
          type="text"
          aria-required
          value={form.kubePod}
          onChange={(e) => update("kubePod", e.target.value)}
          disabled={pending}
        />
      </Field>
      <Field label="Container (optional)" htmlFor="kube-container">
        <input
          id="kube-container"
          type="text"
          value={form.kubeContainer}
          onChange={(e) => update("kubeContainer", e.target.value)}
          disabled={pending}
        />
      </Field>
    </>
  );
}

function CustomFormFields({
  form,
  update,
  pending,
  firstInputRef,
}: FieldProps) {
  return (
    <>
      <Field
        label="Command"
        htmlFor="custom-cmd"
        hint={
          form.customSkipBootstrap ? (
            <>
              Runs locally via <code>sh -c</code>. Stdio is piped straight to
              the RPC layer — your command must produce a ready agent.
            </>
          ) : (
            <>
              Runs locally via <code>sh -c</code>. The bootstrap script is
              exposed as <code className="selectable">$NEWT_BOOTSTRAP</code>;
              splice it in however you like.
            </>
          )
        }
      >
        <input
          ref={firstInputRef}
          id="custom-cmd"
          type="text"
          aria-required
          aria-describedby={fieldHintId("custom-cmd")}
          value={form.customCommand}
          onChange={(e) => update("customCommand", e.target.value)}
          placeholder={
            form.customSkipBootstrap
              ? "e.g. my-prespawned-agent"
              : 'e.g. ssh user@host "$NEWT_BOOTSTRAP"'
          }
          disabled={pending}
        />
      </Field>
      <CheckboxField
        label="Skip bootstrap (assume command already runs the agent)"
        checked={form.customSkipBootstrap}
        onChange={(checked) => update("customSkipBootstrap", checked)}
        disabled={pending}
      />
    </>
  );
}

// --- Discovery panel (right column) ---------------------------------------

type DiscoveryPanelProps = {
  transport: TransportTag;
  form: FormState;
  setForm: React.Dispatch<React.SetStateAction<FormState>>;
  defaultProfileName: (f: FormState) => string;
};

function DiscoveryPanel(props: DiscoveryPanelProps) {
  switch (props.transport) {
    case "ssh":
      return <SshList {...props} />;
    case "docker":
      return <ContainerList {...props} engine="docker" />;
    case "podman":
      return <ContainerList {...props} engine="podman" />;
    case "kube":
      return <KubeList {...props} />;
    case "custom":
      return null;
  }
}

function ListHeader({
  id,
  title,
  count,
}: {
  id: string;
  title: string;
  count: number | null;
}) {
  return (
    <div className={styles.listHeader}>
      <span id={id}>{title}</span>
      <span>{count === null ? "" : `${count}`}</span>
    </div>
  );
}

function selectFormUpdate(
  setForm: React.Dispatch<React.SetStateAction<FormState>>,
  fn: (f: FormState) => Partial<FormState>,
  defaultProfileName: (f: FormState) => string,
) {
  setForm((f) => {
    const merged = { ...f, ...fn(f) };
    if (!f.nameEdited) merged.connectionName = defaultProfileName(merged);
    return merged;
  });
}

function SshList({ form, setForm, defaultProfileName }: DiscoveryPanelProps) {
  const headerId = useId();
  const [hosts, setHosts] = useState<SshHostEntry[]>([]);
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    setLoading(true);
    (async () => {
      const r = await commands.discoverSshHosts(form.openIn);
      if (r.status === "ok") setHosts(r.data.items);
      setLoading(false);
    })();
  }, [form.openIn]);
  const pick = (h: SshHostEntry) => {
    const value = h.user ? `${h.user}@${h.host}` : h.host;
    selectFormUpdate(setForm, () => ({ sshHost: value }), defaultProfileName);
  };
  return (
    <>
      <ListHeader
        id={headerId}
        title="~/.ssh/config hosts"
        count={hosts.length}
      />
      <div className={styles.listBody} role="group" aria-labelledby={headerId}>
        {loading ? (
          <div className={styles.listEmpty}>Loading…</div>
        ) : hosts.length === 0 ? (
          <div className={styles.listEmpty}>No hosts in ~/.ssh/config.</div>
        ) : (
          hosts.map((h) => {
            const value = h.user ? `${h.user}@${h.host}` : h.host;
            const selected = form.sshHost.trim() === value;
            return (
              <button
                type="button"
                key={`${h.host}-${h.user ?? ""}`}
                className={`${styles.row}${selected ? " " + styles.selected : ""}`}
                aria-current={selected || undefined}
                onClick={() => pick(h)}
              >
                <span className={styles.rowTitle} title={value}>
                  {value}
                </span>
                {h.hostname && h.hostname !== h.host && (
                  <span className={styles.rowSub} title={h.hostname}>
                    <span aria-hidden>→ </span>
                    {h.hostname}
                  </span>
                )}
              </button>
            );
          })
        )}
      </div>
    </>
  );
}

function ContainerList({
  form,
  setForm,
  defaultProfileName,
  engine,
}: DiscoveryPanelProps & { engine: "docker" | "podman" }) {
  const headerId = useId();
  const [items, setItems] = useState<ContainerEntry[]>([]);
  const [warning, setWarning] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    setLoading(true);
    (async () => {
      const r =
        engine === "docker"
          ? await commands.discoverDockerContainers(form.openIn)
          : await commands.discoverPodmanContainers(form.openIn);
      if (r.status === "ok") {
        setItems(r.data.items);
        setWarning(r.data.warning ?? null);
      }
      setLoading(false);
    })();
  }, [engine, form.openIn]);
  const pick = (c: ContainerEntry) => {
    selectFormUpdate(
      setForm,
      () => ({ containerName: c.name || c.id }),
      defaultProfileName,
    );
  };
  // Running containers first, then sorted by name.
  const sorted = useMemo(() => {
    return [...items].sort((a, b) => {
      const ar = a.state.toLowerCase().includes("running") ? 0 : 1;
      const br = b.state.toLowerCase().includes("running") ? 0 : 1;
      if (ar !== br) return ar - br;
      return a.name.localeCompare(b.name);
    });
  }, [items]);
  return (
    <>
      <ListHeader
        id={headerId}
        title={engine === "docker" ? "Docker containers" : "Podman containers"}
        count={warning ? null : items.length}
      />
      <div className={styles.listBody} role="group" aria-labelledby={headerId}>
        {loading ? (
          <div className={styles.listEmpty}>Loading…</div>
        ) : warning ? (
          <div className={styles.listEmpty}>{warning}</div>
        ) : sorted.length === 0 ? (
          <div className={styles.listEmpty}>No containers found.</div>
        ) : (
          sorted.map((c) => {
            const selected = form.containerName.trim() === (c.name || c.id);
            return (
              <button
                type="button"
                key={c.id || c.name}
                className={`${styles.row}${selected ? " " + styles.selected : ""}`}
                aria-current={selected || undefined}
                onClick={() => pick(c)}
              >
                <span className={styles.rowTitle} title={c.name || c.id}>
                  {c.name || c.id}
                </span>
                <span
                  className={styles.rowSub}
                  title={`${c.image}${c.state ? ` · ${c.state}` : ""}`}
                >
                  {c.image}
                  {c.state ? ` · ${c.state}` : ""}
                </span>
              </button>
            );
          })
        )}
      </div>
    </>
  );
}

function KubeList({ form, setForm, defaultProfileName }: DiscoveryPanelProps) {
  const headerId = useId();
  const [contexts, setContexts] = useState<string[]>([]);
  const [pods, setPods] = useState<KubePodEntry[]>([]);
  const [warning, setWarning] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    (async () => {
      const r = await commands.discoverKubeContexts(form.openIn);
      if (r.status === "ok") setContexts(r.data.items);
    })();
  }, [form.openIn]);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    (async () => {
      const r = await commands.discoverKubePods(
        form.openIn,
        form.kubeContext.trim() || null,
        form.kubeNamespace.trim() || null,
      );
      if (cancelled) return;
      if (r.status === "ok") {
        setPods(r.data.items);
        setWarning(r.data.warning ?? null);
      }
      setLoading(false);
    })();
    return () => {
      cancelled = true;
    };
  }, [form.kubeContext, form.kubeNamespace, form.openIn]);

  const pick = (p: KubePodEntry) => {
    selectFormUpdate(
      setForm,
      () => ({
        kubeNamespace: p.namespace,
        kubePod: p.name,
        kubeContainer:
          p.containers.length === 1 ? p.containers[0] : form.kubeContainer,
      }),
      defaultProfileName,
    );
  };

  const pickContext = (ctx: string) => {
    selectFormUpdate(setForm, () => ({ kubeContext: ctx }), defaultProfileName);
  };

  return (
    <>
      <ListHeader
        id={headerId}
        title="Kubernetes pods"
        count={warning ? null : pods.length}
      />
      {contexts.length > 1 && (
        <div
          className={styles.contextChips}
          role="radiogroup"
          aria-label="Kubernetes context"
        >
          {contexts.map((c) => (
            <button
              type="button"
              key={c}
              role="radio"
              aria-checked={form.kubeContext === c}
              onClick={() => pickContext(c)}
              className={`${styles.chip}${form.kubeContext === c ? " " + styles.chipActive : ""}`}
            >
              {c}
            </button>
          ))}
        </div>
      )}
      <div className={styles.listBody} role="group" aria-labelledby={headerId}>
        {loading ? (
          <div className={styles.listEmpty}>Loading…</div>
        ) : warning ? (
          <div className={styles.listEmpty}>{warning}</div>
        ) : pods.length === 0 ? (
          <div className={styles.listEmpty}>No pods found.</div>
        ) : (
          pods.map((p) => {
            const selected =
              form.kubePod.trim() === p.name &&
              (!form.kubeNamespace.trim() ||
                form.kubeNamespace.trim() === p.namespace);
            return (
              <button
                type="button"
                key={`${p.namespace}/${p.name}`}
                className={`${styles.row}${selected ? " " + styles.selected : ""}`}
                aria-current={selected || undefined}
                onClick={() => pick(p)}
              >
                <span
                  className={styles.rowTitle}
                  title={`${p.namespace}/${p.name}`}
                >
                  {p.namespace}/{p.name}
                </span>
                {p.containers.length > 0 && (
                  <span
                    className={styles.rowSub}
                    title={p.containers.join(", ")}
                  >
                    {p.containers.join(", ")}
                  </span>
                )}
              </button>
            );
          })
        )}
      </div>
    </>
  );
}
