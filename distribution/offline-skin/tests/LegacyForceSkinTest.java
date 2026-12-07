import com.mojang.authlib.GameProfile;
import com.mojang.authlib.minecraft.MinecraftProfileTexture;
import com.mojang.authlib.properties.Property;
import com.mojang.authlib.yggdrasil.YggdrasilAuthenticationService;
import com.mojang.authlib.yggdrasil.YggdrasilMinecraftSessionService;

import java.lang.reflect.Field;
import java.net.Proxy;
import java.nio.charset.StandardCharsets;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.Signature;
import java.util.Base64;
import java.util.Map;
import java.util.UUID;

public final class LegacyForceSkinTest {
    private static final UUID ID = UUID.fromString("12345678-1234-1234-1234-123456789abc");
    private static final UUID OFFLINE = UUID.nameUUIDFromBytes("OfflinePlayer:Player".getBytes(StandardCharsets.UTF_8));
    private static final String ORIGIN = "https://textures.minecraft.net/texture/";

    public static void main(String[] args) throws Exception {
        KeyPairGenerator keys = KeyPairGenerator.getInstance("RSA");
        keys.initialize(2048);
        KeyPair key = keys.generateKeyPair();
        Session service = new Session();
        Field publicKey = YggdrasilMinecraftSessionService.class.getDeclaredField("publicKey");
        publicKey.setAccessible(true);
        publicKey.set(service, key.getPublic());

        GameProfile own = profile(OFFLINE, "Player", key, "server");
        GameProfile other = profile(UUID.randomUUID(), "Other", key, "other");
        service.reply = profile(ID, "Player", key, "provider");
        Map<MinecraftProfileTexture.Type, MinecraftProfileTexture> textures = service.getTextures(own, true);
        check(textures.get(MinecraftProfileTexture.Type.SKIN), "provider");
        check(textures.get(MinecraftProfileTexture.Type.CAPE), "server-cape");
        check(service.getTextures(other, true).get(MinecraftProfileTexture.Type.SKIN), "other");

        service.reply = profile(ID, "Player", keys.generateKeyPair(), "untrusted");
        check(service.getTextures(own, true).get(MinecraftProfileTexture.Type.SKIN), "server");
        System.out.println("PASS: 1.8.9 Authlib keeps capes and native signature checks with Force skin");
    }

    private static GameProfile profile(UUID id, String name, KeyPair key, String skin) throws Exception {
        GameProfile profile = new GameProfile(id, name);
        String json = "{\"textures\":{\"SKIN\":{\"url\":\"" + ORIGIN + skin + "\"},"
                + "\"CAPE\":{\"url\":\"" + ORIGIN + skin + "-cape\"}}}";
        String payload = Base64.getEncoder().encodeToString(json.getBytes(StandardCharsets.UTF_8));
        Signature signature = Signature.getInstance("SHA1withRSA");
        signature.initSign(key.getPrivate());
        signature.update(payload.getBytes(StandardCharsets.UTF_8));
        profile.getProperties().put("textures", new Property("textures", payload,
                Base64.getEncoder().encodeToString(signature.sign())));
        return profile;
    }

    private static void check(MinecraftProfileTexture texture, String suffix) {
        if (texture == null || !texture.getUrl().equals(ORIGIN + suffix)) {
            throw new AssertionError("Wrong texture for " + suffix);
        }
    }

    public static final class Session extends YggdrasilMinecraftSessionService {
        private GameProfile reply;

        public Session() {
            super(new YggdrasilAuthenticationService(Proxy.NO_PROXY, "fixture"));
        }

        @Override
        public GameProfile fillProfileProperties(GameProfile profile, boolean secure) {
            if (!profile.getId().equals(ID) || !secure) throw new AssertionError("Wrong provider lookup");
            return reply;
        }
    }
}
