import Image from "next/image";

type Props = { src: string; alt: string; priority?: boolean; small?: boolean };

export function Shot({ src, alt, priority, small }: Props) {
  return (
    <figure className={`shot reveal${small ? " sm" : ""}`}>
      <div className="shot-frame">
        <Image
          src={src}
          alt={alt}
          width={1440}
          height={900}
          priority={priority}
          sizes={small ? "(max-width: 900px) 100vw, 640px" : "(max-width: 1100px) 100vw, 1060px"}
        />
      </div>
    </figure>
  );
}
