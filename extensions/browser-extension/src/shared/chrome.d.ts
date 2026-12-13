/// <reference lib="dom" />

declare namespace chrome {
  namespace runtime {
    interface LastError {
      message?: string;
    }
    interface MessageSender {
      tab?: tabs.Tab;
      frameId?: number;
      id?: string;
      url?: string;
      origin?: string;
    }
    const id: string;
    const lastError: LastError | undefined;
    function getURL(path: string): string;
    function sendNativeMessage(
      application: string,
      message: unknown,
      responseCallback?: (response: unknown) => void
    ): Promise<unknown> | void;
    function sendMessage(
      message: unknown,
      responseCallback?: (response: unknown) => void
    ): Promise<unknown> | void;
    const onMessage: {
      addListener(
        callback: (
          message: unknown,
          sender: MessageSender,
          sendResponse: (response?: unknown) => void
        ) => boolean | void
      ): void;
    };
    const onInstalled: {
      addListener(callback: (details: { reason: string }) => void): void;
    };
    const onStartup: {
      addListener(callback: () => void): void;
    };
  }

  namespace storage {
    interface StorageArea {
      get(keys?: string | string[] | Record<string, unknown> | null): Promise<Record<string, unknown>>;
      set(items: Record<string, unknown>): Promise<void>;
    }
    interface StorageChange {
      oldValue?: unknown;
      newValue?: unknown;
    }
    const local: StorageArea;
    const onChanged: {
      addListener(
        callback: (changes: Record<string, StorageChange>, areaName: string) => void
      ): void;
    };
  }

  namespace downloads {
    interface DownloadItem {
      id: number;
      url: string;
      finalUrl?: string;
      referrer?: string;
      filename?: string;
      mime?: string;
      state?: 'in_progress' | 'interrupted' | 'complete';
      fileSize?: number;
      totalBytes?: number;
      byExtensionId?: string;
      danger?: string;
    }
    interface DownloadQuery {
      id?: number;
      url?: string;
    }
    const onCreated: {
      addListener(callback: (downloadItem: DownloadItem) => void): void;
    };
    function pause(downloadId: number, callback?: () => void): Promise<void>;
    function resume(downloadId: number, callback?: () => void): Promise<void>;
    function cancel(downloadId: number, callback?: () => void): Promise<void>;
    function erase(query: DownloadQuery, callback?: (erasedIds: number[]) => void): Promise<number[]>;
    function download(options: { url: string; filename?: string }): Promise<number>;
  }

  namespace cookies {
    interface Cookie {
      name: string;
      value: string;
      domain: string;
      path: string;
    }
    function getAll(details: { url: string }): Promise<Cookie[]>;
  }

  namespace contextMenus {
    type ContextType = 'all' | 'page' | 'frame' | 'selection' | 'link' | 'editable' | 'image' | 'video' | 'audio';
    interface CreateProperties {
      id: string;
      title: string;
      contexts: ContextType[];
    }
    interface OnClickData {
      menuItemId: string | number;
      linkUrl?: string;
      srcUrl?: string;
      pageUrl?: string;
      mediaType?: string;
    }
    function create(createProperties: CreateProperties, callback?: () => void): void;
    function removeAll(callback?: () => void): Promise<void> | void;
    const onClicked: {
      addListener(callback: (info: OnClickData, tab?: tabs.Tab) => void): void;
    };
  }

  namespace webRequest {
    interface HttpHeader {
      name: string;
      value?: string;
    }
    interface WebRequestDetails {
      requestId: string;
      url: string;
      method: string;
      tabId: number;
      type: string;
      timeStamp: number;
      initiator?: string;
      documentUrl?: string;
    }
    interface WebRequestHeadersDetails extends WebRequestDetails {
      requestHeaders?: HttpHeader[];
    }
    interface WebResponseHeadersDetails extends WebRequestDetails {
      statusCode: number;
      responseHeaders?: HttpHeader[];
    }
    interface RequestFilter {
      urls: string[];
      types?: string[];
      tabId?: number;
    }
    const onBeforeRequest: {
      addListener(
        callback: (details: WebRequestDetails) => void,
        filter: RequestFilter
      ): void;
    };
    const onSendHeaders: {
      addListener(
        callback: (details: WebRequestHeadersDetails) => void,
        filter: RequestFilter,
        extraInfoSpec?: string[]
      ): void;
    };
    const onHeadersReceived: {
      addListener(
        callback: (details: WebResponseHeadersDetails) => void,
        filter: RequestFilter,
        extraInfoSpec?: string[]
      ): void;
    };
    const onResponseStarted: {
      addListener(
        callback: (details: WebResponseHeadersDetails) => void,
        filter: RequestFilter,
        extraInfoSpec?: string[]
      ): void;
    };
    const onCompleted: {
      addListener(
        callback: (details: WebRequestDetails) => void,
        filter: RequestFilter
      ): void;
    };
    const onErrorOccurred: {
      addListener(
        callback: (details: WebRequestDetails) => void,
        filter: RequestFilter
      ): void;
    };
  }

  namespace tabs {
    interface Tab {
      id?: number;
      url?: string;
      title?: string;
      active?: boolean;
      windowId?: number;
    }
    interface ChangeInfo {
      status?: string;
      url?: string;
      title?: string;
    }
    function query(queryInfo: { active?: boolean; currentWindow?: boolean }): Promise<Tab[]>;
    function get(tabId: number): Promise<Tab>;
    function sendMessage(tabId: number, message: unknown, options?: { frameId?: number }): Promise<unknown>;
    const onRemoved: {
      addListener(callback: (tabId: number) => void): void;
    };
    const onUpdated: {
      addListener(callback: (tabId: number, changeInfo: ChangeInfo, tab: Tab) => void): void;
    };
    const onActivated: {
      addListener(callback: (activeInfo: { tabId: number; windowId: number }) => void): void;
    };
  }

  namespace action {
    function setBadgeText(details: { text: string; tabId?: number }): Promise<void>;
    function setBadgeBackgroundColor(details: { color: string; tabId?: number }): Promise<void>;
  }
}
