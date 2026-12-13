interface DolphinLogoProps {
  className?: string;
}

/**
 * Clean diving-dolphin silhouette mark for Dolphin Download Manager.
 */
export function DolphinLogo({ className = "h-4 w-4" }: DolphinLogoProps) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={className}
      aria-hidden="true"
    >
      <path
        d="M19.8 6.4c-.7-.9-1.9-1.4-3.3-1.4-2.1 0-4.2.9-5.9 2.4-.9-.6-2.1-.9-3.2-.6-.2.05-.35.25-.28.45.28.75.72 1.38 1.25 1.87-1.45 1.55-2.62 3.38-3.42 5.28-.24.57-.44 1.17-.56 1.78-.92.42-1.86.95-2.54 1.65-.2.21-.03.56.26.52.86-.12 1.74-.45 2.49-.94.43.84 1.13 1.48 1.98 1.8.27.1.54-.13.48-.41-.18-.85-.06-1.74.34-2.48 1.05-1.96 2.74-3.65 4.82-4.65.83-.4 1.76-.66 2.75-.74.82-.07 1.6.1 2.26.44.23.12.51-.04.51-.3 0-.14-.06-.28-.17-.37-.53-.44-.83-.97-.93-1.56.45-.12.9-.24 1.33-.35.27-.07.37-.4.17-.6-.28-.29-.6-.6-.93-.89z"
        fill="currentColor"
      />
      <path
        d="M4.5 20.2c2.1-.6 4.4-.5 6.5.2 2.2.7 4.6.8 6.8.1 1.1-.35 2.1-.9 2.9-1.6"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        opacity="0.55"
      />
    </svg>
  );
}
