import type { SVGProps } from "react";

type DeviceTypeIconProps = SVGProps<SVGSVGElement> & {
  type: "phone" | "pc";
};

export function BrandMark(props: SVGProps<SVGSVGElement>) {
  return (
    <svg viewBox="0 0 32 32" fill="none" aria-hidden="true" {...props}>
      <path
        d="M7 25 15.5 7 24 25M10 18.5h11"
        stroke="currentColor"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeWidth="2.2"
      />
      <circle cx="25.5" cy="8" r="2" fill="currentColor" />
    </svg>
  );
}

export function DeviceTypeIcon({ type, ...props }: DeviceTypeIconProps) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth="1.7"
      aria-hidden="true"
      {...props}
    >
      {type === "phone" ? (
        <>
          <rect x="6.5" y="2.5" width="11" height="19" rx="2" />
          <path d="M10 5h4M11 18.5h2" />
        </>
      ) : (
        <>
          <rect x="2.5" y="3" width="19" height="13" rx="1.5" />
          <path d="M9 21h6m-3-5v5" />
        </>
      )}
    </svg>
  );
}
