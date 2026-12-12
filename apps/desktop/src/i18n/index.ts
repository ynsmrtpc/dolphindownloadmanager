import { en } from "./en";
import { tr, type TranslationDict } from "./tr";
import type { UiLang } from "../types/ddm";

const dictionaries: Record<UiLang, TranslationDict> = {
  tr,
  en,
};

export function getDict(lang: UiLang): TranslationDict {
  return dictionaries[lang] ?? tr;
}

export function interpolate(
  template: string,
  vars: Record<string, string | number>,
): string {
  return template.replace(/\{(\w+)\}/g, (_, key: string) =>
    key in vars ? String(vars[key]) : `{${key}}`,
  );
}

export type { TranslationDict };
