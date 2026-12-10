import Image from "next/image";

type Props = { src: string; alt: string; priority?: boolean; sizes?: string };

export function Shot({ src, alt, priority, sizes = "(max-width: 960px) 100vw, 700px" }: Props) {
  return (
    <figure className="frame">
      <Image src={src} alt={alt} width={1440} height={900} priority={priority} sizes={sizes} />
    </figure>
  );
}
