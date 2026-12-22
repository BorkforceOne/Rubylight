/** The addresses of the language files, by language (i18n/plugin.mjs). */
declare module 'virtual:languages' {
  const files: Readonly<Record<string, string>>;
  export default files;
}
