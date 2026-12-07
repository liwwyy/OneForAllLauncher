import com.google.common.collect.ImmutableMultimap;
import com.mojang.authlib.GameProfile;
import com.mojang.authlib.SignatureState;
import com.mojang.authlib.minecraft.MinecraftProfileTextures;
import com.mojang.authlib.properties.Property;
import com.mojang.authlib.properties.PropertyMap;
import com.mojang.authlib.services.MinecraftServicesDiscoveryService;
import com.mojang.authlib.services.MinecraftServicesKeyInfo;
import com.mojang.authlib.services.MinecraftServicesSessionService;
import com.mojang.authlib.services.ProfileResult;
import com.mojang.authlib.services.ServicesKeyInfo;
import com.mojang.authlib.services.response.discovery.Discovery;
import com.mojang.authlib.services.response.discovery.DiscoveryResponse;
import com.mojang.authlib.services.response.discovery.Endpoint;
import com.mojang.authlib.services.response.discovery.Endpoints;

import java.io.File;
import java.lang.reflect.Constructor;
import java.net.Proxy;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.Signature;
import java.util.Base64;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Supplier;
import java.util.regex.Pattern;

/** Real 26.3 Authlib with a synthetic provider response and its own test signing key. */
public final class ElybySkinTest {
    private static final UUID REGISTERED = UUID.fromString("12345678-1234-1234-1234-123456789abc");
    private static final UUID OFFLINE = UUID.nameUUIDFromBytes("OfflinePlayer:Player".getBytes(StandardCharsets.UTF_8));
    private static final String SKIN = "https://textures.minecraft.net/texture/0123456789";

    public static void main(String[] args) throws Exception {
        if (args[0].equals("prepare")) {
            javax.imageio.ImageIO.write(new java.awt.image.BufferedImage(64, 64, 2), "png", new File(args[1]));
            return;
        }
        boolean enabled = Boolean.parseBoolean(args[0]);
        run(enabled);
        String[] paths = System.getProperty("java.class.path").split(Pattern.quote(File.pathSeparator));
        URL[] urls = new URL[paths.length];
        for (int i = 0; i < paths.length; i++) urls[i] = new File(paths[i]).toURI().toURL();
        try (URLClassLoader restricted = new URLClassLoader(urls, ClassLoader.getPlatformClassLoader()) {
            @Override
            protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
                if (name.startsWith("oneforall.elyby.skin.")) throw new ClassNotFoundException(name);
                return super.loadClass(name, resolve);
            }
        }) {
            Class.forName("ElybySkinTest", true, restricted).getMethod("run", boolean.class).invoke(null, enabled);
        }
        System.out.println("PASS: Authlib skins with a restricted loader, enabled=" + enabled
                + ", force=" + System.getProperty("oneforall.forceSkin", "off"));
    }

    public static void run(boolean enabled) throws Exception {
        KeyPairGenerator generator = KeyPairGenerator.getInstance("RSA");
        generator.initialize(4096);
        KeyPair keys = generator.generateKeyPair();
        ServicesKeyInfo verify = MinecraftServicesKeyInfo.parse(keys.getPublic().getEncoded());
        Session session = new Session(verify);
        String mode = System.getProperty("oneforall.forceSkin", "");
        if (!mode.isEmpty()) {
            forceSkin(session, keys, verify, mode.equals("local"));
            return;
        }
        GameProfile own = new GameProfile(OFFLINE, "Player");
        require(session.getPackedTextures(new GameProfile(OFFLINE, "Other")) == null, "Matched a different name");
        require(session.getPackedTextures(new GameProfile(REGISTERED, "Player")) == null, "Matched a different UUID");
        require(session.getPackedTextures(new GameProfile(UUID.randomUUID(), "Other")) == null, "Matched another player");

        Property existing = new Property("textures", "keep this property");
        require(session.getPackedTextures(profile(OFFLINE, existing)) == existing, "Server texture was replaced");
        Property marker = session.getPackedTextures(own);
        require((marker != null) == enabled, "Unexpected own-player texture fallback");
        require(session.lookups == 0, "Profile selection ran a network lookup");
        if (!enabled) return;

        String json = "{\"textures\":{\"SKIN\":{\"url\":\"" + SKIN + "\"}}}";
        String packed = Base64.getEncoder().encodeToString(json.getBytes(StandardCharsets.UTF_8));
        Signature signer = Signature.getInstance(verify.signature().getAlgorithm());
        signer.initSign(keys.getPrivate());
        signer.update(packed.getBytes(StandardCharsets.UTF_8));
        String sig = Base64.getEncoder().encodeToString(signer.sign());
        Property signed = new Property("textures", packed, sig);

        session.reply = new ProfileResult(profile(REGISTERED, signed));
        MinecraftProfileTextures textures = session.unpackTextures(marker);
        require(textures.skin() != null && SKIN.equals(textures.skin().getUrl()), "Signed fallback texture was not decoded");
        require(textures.signatureState() == SignatureState.SIGNED, "Signature state changed");
        require(own.id().equals(OFFLINE) && own.properties().isEmpty(), "Game profile was changed");

        session.reply = new ProfileResult(profile(OFFLINE, signed));
        require(session.unpackTextures(marker) == MinecraftProfileTextures.EMPTY, "Used the wrong provider profile");

        session.reply = new ProfileResult(profile(REGISTERED, new Property("textures", packed)));
        require(session.unpackTextures(marker) == MinecraftProfileTextures.EMPTY, "Accepted unsigned texture");

        session.reply = new ProfileResult(profile(REGISTERED, new Property("textures", packed, "AA==")));
        require(session.unpackTextures(marker) == MinecraftProfileTextures.EMPTY, "Accepted invalid signature");

        session.reply = null;
        require(session.unpackTextures(marker) == MinecraftProfileTextures.EMPTY, "Missing provider profile broke rendering");
    }

    private static void forceSkin(Session session, KeyPair keys, ServicesKeyInfo verify, boolean local) throws Exception {
        String serverSkin = "https://textures.minecraft.net/texture/server";
        String serverCape = "https://textures.minecraft.net/texture/cape";
        String serverElytra = "https://textures.minecraft.net/texture/elytra";
        Property original = signed(keys, verify, "{\"textures\":{\"SKIN\":{\"url\":\"" + serverSkin
                + "\"},\"CAPE\":{\"url\":\"" + serverCape + "\"},\"ELYTRA\":{\"url\":\"" + serverElytra + "\"}}}");
        Property provider = signed(keys, verify, "{\"textures\":{\"SKIN\":{\"url\":\"" + SKIN + "\"}}}");
        UUID gameId = local ? REGISTERED : OFFLINE;
        GameProfile own = profile(gameId, original);
        require(session.getPackedTextures(profile(UUID.randomUUID(), original)) == original, "Changed another player");
        require(session.getPackedTextures(new GameProfile(gameId, "Other", own.properties())) == original,
                "Matched another account name");
        Property marker = session.getPackedTextures(own);
        require(marker != original && session.getPackedTextures(own) == marker, "Missing stable own-player marker");
        require(session.lookups == 0, "Profile lookup happened before asynchronous decode");
        require(session.unpackTextures(original).skin().getUrl().equals(serverSkin), "Original property changed");
        session.reply = new ProfileResult(profile(REGISTERED, provider));
        MinecraftProfileTextures textures = session.unpackTextures(marker);
        String skin = textures.skin().getUrl();
        require(local ? skin.startsWith("http://127.0.0.1:") : skin.equals(SKIN), "Selected skin did not win");
        require(textures.cape().getUrl().equals(serverCape), "Changed server cape");
        require(textures.elytra().getUrl().equals(serverElytra), "Changed server elytra");
        require(textures.signatureState() == (local ? SignatureState.UNSIGNED : SignatureState.SIGNED),
                "Reported incorrect signature state for the replacement skin");
        require(own.id().equals(gameId), "Changed player identity");
        if (!local) {
            session.reply = new ProfileResult(profile(REGISTERED, new Property("textures", provider.value(), "AA==")));
            require(session.unpackTextures(marker).skin().getUrl().equals(serverSkin), "Accepted invalid signature");
            session.reply = null;
            require(session.unpackTextures(marker).skin().getUrl().equals(serverSkin), "Missing fallback broke server skin");
        }
    }

    private static Property signed(KeyPair keys, ServicesKeyInfo verify, String json) throws Exception {
        String packed = Base64.getEncoder().encodeToString(json.getBytes(StandardCharsets.UTF_8));
        Signature signer = Signature.getInstance(verify.signature().getAlgorithm());
        signer.initSign(keys.getPrivate());
        signer.update(packed.getBytes(StandardCharsets.UTF_8));
        return new Property("textures", packed, Base64.getEncoder().encodeToString(signer.sign()));
    }

    private static GameProfile profile(UUID id, Property texture) {
        return new GameProfile(id, "Player", new PropertyMap(ImmutableMultimap.of("textures", texture)));
    }

    private static MinecraftServicesDiscoveryService discovery() throws ReflectiveOperationException {
        Endpoints empty = Endpoints.empty();
        String textureUrl = "https://textures.minecraft.net/texture/{textureId}";
        Endpoints profiles = new Endpoints(Map.of("getTexture", new Endpoint(textureUrl, List.of(textureUrl))));
        DiscoveryResponse response = new DiscoveryResponse("test", "minecraft",
                new Discovery("minecraft", empty, empty, empty, profiles, empty));
        Constructor<MinecraftServicesDiscoveryService> constructor =
                MinecraftServicesDiscoveryService.class.getDeclaredConstructor(Proxy.class, boolean.class, Supplier.class);
        constructor.setAccessible(true);
        return constructor.newInstance(Proxy.NO_PROXY, false, (Supplier<DiscoveryResponse>) () -> response);
    }

    private static void require(boolean condition, String reason) {
        if (!condition) throw new AssertionError(reason);
    }

    public static final class Session extends MinecraftServicesSessionService {
        private ProfileResult reply;
        private int lookups;

        public Session(ServicesKeyInfo key) throws ReflectiveOperationException {
            super(type -> List.of(key), Proxy.NO_PROXY, discovery());
        }

        @Override
        public ProfileResult fetchProfile(UUID id, boolean secure) {
            require(REGISTERED.equals(id) && secure, "Requested the wrong or unsigned profile");
            lookups++;
            return reply;
        }
    }
}
