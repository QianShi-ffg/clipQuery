<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import MarkdownIt from 'markdown-it';
  import { onMount, tick } from 'svelte';
  import { fly } from 'svelte/transition';

  type Settings = {
    endpoint: string;
    api_key: string;
    model: string;
  };

  type ChatMessage = {
    role: 'user' | 'assistant';
    content: string;
    loading?: boolean;
  };

  const currentWindow = getCurrentWindow();
  const markdown = new MarkdownIt({
    breaks: true,
    html: false,
    linkify: true
  });

  let messages: ChatMessage[] = [];
  let loading = false;
  let inputText = '';
  let panelPinned = false;
  let shouldFollowConversation = true;
  let panelState: 'opening' | 'open' | 'closing' = 'opening';
  let settingsSaving = false;
  let settingsStatus = '';
  let page: 'chat' | 'settings' = 'chat';
  let pageDirection: 1 | -1 = 1;
  let composerTextarea: HTMLTextAreaElement;
  let conversationElement: HTMLElement;
  let settings: Settings = {
    endpoint: 'https://api.openai.com/v1',
    api_key: '',
    model: 'gpt-4o-mini'
  };

  onMount(async () => {
    await refreshSettings();
    panelPinned = await invoke<boolean>('get_panel_pinned');
    requestAnimationFrame(() => {
      panelState = 'open';
    });

    await listen<{ text: string }>('selection-to-input', (event) => {
      inputText = event.payload.text;
      goChat();
      void scrollComposerToBottom();
    });

    await listen('panel-open', () => {
      panelState = 'opening';
      requestAnimationFrame(() => {
        panelState = 'open';
      });
    });

    await listen('panel-closing', () => {
      goChat();
      panelState = 'closing';
    });

    await listen('open-settings', async () => {
      await refreshSettings();
      settingsStatus = '';
      goSettings();
    });

    await listen('assistant-loading', () => {
      loading = true;
      void scrollConversationToBottom();
    });

    await listen<{ delta: string }>('assistant-delta', (event) => {
      appendAssistantDelta(event.payload.delta);
    });

    await listen<{ answer: string }>('assistant-result', (event) => {
      finishAssistantMessage(event.payload.answer);
      loading = false;
      void scrollConversationToBottom();
    });

    await listen<{ message: string }>('assistant-error', (event) => {
      finishAssistantMessage(`请求失败：${event.payload.message}\n\n请在托盘菜单中点击“设置”，配置 URL、模型和 API Key。`);
      loading = false;
      void scrollConversationToBottom();
    });

    await invoke('panel_ready');
  });

  async function refreshSettings() {
    settings = await invoke<Settings>('load_settings');
  }

  async function saveSettings() {
    settingsSaving = true;
    settingsStatus = '';
    try {
      settings = await invoke<Settings>('save_settings', { settings });
      settingsStatus = '已保存';
    } catch (error) {
      settingsStatus = String(error);
    } finally {
      settingsSaving = false;
    }
  }

  async function scrollComposerToBottom() {
    await tick();
    if (composerTextarea) {
      composerTextarea.scrollTop = composerTextarea.scrollHeight;
    }
  }

  async function scrollConversationToBottom() {
    await tick();
    if (conversationElement && shouldFollowConversation) {
      conversationElement.scrollTop = conversationElement.scrollHeight;
    }
  }

  function updateConversationFollowState() {
    if (!conversationElement) return;
    const distanceToBottom =
      conversationElement.scrollHeight -
      conversationElement.scrollTop -
      conversationElement.clientHeight;
    shouldFollowConversation = distanceToBottom <= 16;
  }

  async function sendMessage() {
    const text = inputText.trim();
    if (!text || loading) return;
    loading = true;
    messages = [
      ...messages,
      { role: 'user', content: text },
      { role: 'assistant', content: '', loading: true }
    ];
    inputText = '';
    shouldFollowConversation = true;
    void scrollComposerToBottom();
    void scrollConversationToBottom();
    await invoke('send_message', { text });
  }

  function appendAssistantDelta(delta: string) {
    const next = [...messages];
    const index = next.length - 1;
    if (index >= 0 && next[index].role === 'assistant') {
      next[index] = {
        ...next[index],
        content: next[index].content + delta,
        loading: false
      };
    } else {
      next.push({ role: 'assistant', content: delta });
    }
    messages = next;
    void scrollConversationToBottom();
  }

  function finishAssistantMessage(content: string) {
    const next = [...messages];
    const index = next.length - 1;
    if (index >= 0 && next[index].role === 'assistant') {
      next[index] = {
        ...next[index],
        content,
        loading: false
      };
    } else {
      next.push({ role: 'assistant', content });
    }
    messages = next;
    void scrollConversationToBottom();
  }

  function renderMarkdown(content: string) {
    return markdown.render(content);
  }

  function onComposerKeydown(event: KeyboardEvent) {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      void sendMessage();
    }
  }

  async function closePanel() {
    panelState = 'closing';
    await invoke('hide_panel');
  }

  async function minimizePanel() {
    await invoke('minimize_panel');
  }

  async function toggleMaximizePanel() {
    await invoke('toggle_panel_maximize');
  }

  async function togglePanelPinned() {
    panelPinned = await invoke<boolean>('toggle_panel_pinned');
  }

  function goSettings() {
    pageDirection = 1;
    page = 'settings';
  }

  function goChat() {
    pageDirection = -1;
    page = 'chat';
  }

  function pageInSlide() {
    return {
      x: pageDirection * 330,
      duration: 190,
      opacity: 1
    };
  }

  function pageOutSlide() {
    return {
      x: pageDirection * -330,
      duration: 160,
      opacity: 1
    };
  }

  function canStartWindowDrag(event: PointerEvent) {
    if (event.button !== 0) return false;
    const target = event.target;
    if (!(target instanceof Element)) return false;
    return !target.closest(
      'button, input, textarea, select, a, [role="button"], .no-window-drag'
    );
  }

  async function startWindowDrag(event: PointerEvent) {
    if (!canStartWindowDrag(event)) return;
    event.preventDefault();
    try {
      await currentWindow.startDragging();
    } catch {
      // The OS can reject drag start if the pointer sequence has already been consumed.
    }
  }

  function onComposerInput() {
    void scrollComposerToBottom();
  }

  function onSettingsInput() {
    settingsStatus = '';
  }
</script>

{#snippet settingsIcon()}
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <circle cx="12" cy="12" r="3" />
    <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1-2 3.4-.2-.1a1.7 1.7 0 0 0-2 .2 7 7 0 0 1-1.7.7 1.7 1.7 0 0 0-1.4 1.5v.3h-4v-.3a1.7 1.7 0 0 0-1.4-1.5 7 7 0 0 1-1.7-.7 1.7 1.7 0 0 0-2-.2l-.2.1-2-3.4.1-.1A1.7 1.7 0 0 0 4.6 15 7.2 7.2 0 0 1 4.4 12a7.2 7.2 0 0 1 .2-3 1.7 1.7 0 0 0-.3-1.9L4.2 7l2-3.4.2.1a1.7 1.7 0 0 0 2-.2 7 7 0 0 1 1.7-.7A1.7 1.7 0 0 0 11.5 1v-.3h4V1a1.7 1.7 0 0 0 1.4 1.5 7 7 0 0 1 1.7.7 1.7 1.7 0 0 0 2 .2l.2-.1 2 3.4-.1.1A1.7 1.7 0 0 0 19.4 9a7.2 7.2 0 0 1 .2 3 7.2 7.2 0 0 1-.2 3Z" />
  </svg>
{/snippet}

{#snippet pinIcon()}
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <path d="m15 4 5 5-3.2 3.2.8 4.3-1.1 1.1-4.7-4.7-5 5H5.4v-1.4l5-5-4.7-4.7 1.1-1.1 4.3.8L15 4Z" />
    <path d="m9.9 14.1 4 4" />
  </svg>
{/snippet}

<main class={`window-shell panel-window ${panelState}`}>
  <section class={`glass-surface panel-surface ${page === 'settings' ? 'settings-view' : ''}`}>
    <header class="panel-header" role="toolbar" tabindex="0" on:pointerdown={startWindowDrag}>
      <div class="brand">
        {#if page === 'settings'}
          <button class="back-button" on:pointerdown|stopPropagation on:click={goChat} aria-label="Back">
            <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M10 3 5 8l5 5" /></svg>
          </button>
          <div>Settings</div>
        {:else}
          <div>ClipQuery</div>
        {/if}
      </div>
      <div class="window-actions no-window-drag">
        {#if page === 'chat'}
          <button class="caption-button" on:pointerdown|stopPropagation on:click={goSettings} aria-label="Settings">
            {@render settingsIcon()}
          </button>
          <button
            class={`caption-button pin-button ${panelPinned ? 'active' : ''}`}
            on:pointerdown|stopPropagation
            on:click={togglePanelPinned}
            aria-label={panelPinned ? 'Unpin from desktop' : 'Pin to desktop'}
            aria-pressed={panelPinned}
            title={panelPinned ? 'Unpin' : 'Pin'}
          >
            {@render pinIcon()}
          </button>
        {/if}
        <button class="caption-button close-button" on:pointerdown|stopPropagation on:click={closePanel} aria-label="Close">
          <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9" /></svg>
        </button>
      </div>
    </header>

    <div class="page-stage">
    {#if page === 'settings'}
      <section
        class="page-view settings-page no-window-drag"
        aria-label="AI settings"
        in:fly={pageInSlide()}
        out:fly={pageOutSlide()}
      >
        <label>
          <span>Base URL</span>
          <input bind:value={settings.endpoint} on:input={onSettingsInput} placeholder="https://api.deepseek.com" />
        </label>
        <label>
          <span>Model</span>
          <input bind:value={settings.model} on:input={onSettingsInput} placeholder="gpt-4o-mini" />
        </label>
        <label>
          <span>API Key</span>
          <input bind:value={settings.api_key} on:input={onSettingsInput} type="password" placeholder="sk-..." />
        </label>
        <div class="settings-actions">
          <span>{settingsStatus}</span>
          <button on:click={saveSettings} disabled={settingsSaving}>
            {settingsSaving ? '保存中...' : '保存'}
          </button>
        </div>
      </section>
    {:else}
      <div class="page-view chat-page" in:fly={pageInSlide()} out:fly={pageOutSlide()}>
      <section class="conversation no-window-drag" bind:this={conversationElement} on:scroll={updateConversationFollowState}>
        <h2>Response</h2>
        {#if messages.length === 0}
          <article class="answer-card">
            <p>发送输入框中的内容后，回复会显示在这里。</p>
          </article>
        {:else}
          {#each messages as message}
            <article class={`message-card ${message.role}`} class:loading={message.loading}>
              {#if message.loading && !message.content}
                <span class="pulse"></span>
              {/if}
              {#if message.role === 'assistant'}
                <div class="markdown-body">{@html renderMarkdown(message.content || 'Generating...')}</div>
              {:else}
                <p>{message.content}</p>
              {/if}
            </article>
          {/each}
        {/if}
      </section>

      <footer class="composer no-window-drag">
        <textarea
          bind:this={composerTextarea}
          bind:value={inputText}
          on:input={onComposerInput}
          on:keydown={onComposerKeydown}
          placeholder="Ask ClipQuery..."
          rows="3"
        ></textarea>
        <div class="composer-actions">
          <button class="send-button" on:click={sendMessage} disabled={loading || !inputText.trim()} aria-label="Send">
            {loading ? '...' : 'send'}
          </button>
        </div>
      </footer>
      </div>
    {/if}
    </div>
  </section>
</main>
