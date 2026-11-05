// Soft bodies: cloth over a sphere and a box, a box on a soft cube, restitution, a skinned cape. Arguments tune the cloth scene: [N=31] [friction=0.2] [compliance=0] [y0=1.5].
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/SoftBody/SoftBodySharedSettings.h>
#include <Jolt/Physics/SoftBody/SoftBodyCreationSettings.h>
#include <Jolt/Physics/SoftBody/SoftBodyMotionProperties.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <cmath>
#include <cstdio>
#include <functional>
using namespace JPH;
class OLP : public ObjectLayerPairFilter { public: bool ShouldCollide(ObjectLayer, ObjectLayer) const override { return true; } };
class BPL : public BroadPhaseLayerInterface { public: uint GetNumBroadPhaseLayers() const override { return 1; } BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer) const override { return BroadPhaseLayer(0); }
#if defined(JPH_EXTERNAL_PROFILE) || defined(JPH_PROFILE_ENABLED)
const char *GetBroadPhaseLayerName(BroadPhaseLayer) const override { return ""; }
#endif
};
class OVB : public ObjectVsBroadPhaseLayerFilter { public: bool ShouldCollide(ObjectLayer, BroadPhaseLayer) const override { return true; } };
using Vertex = SoftBodySharedSettings::Vertex;

static Ref<SoftBodySharedSettings> Cloth(uint nx, uint nz, float sp, std::function<float(uint,uint)> im, SoftBodySharedSettings::VertexAttributes a, SoftBodySharedSettings::EBendType bt)
{
  Ref<SoftBodySharedSettings> s = new SoftBodySharedSettings;
  Vec3 off(-0.5f*sp*(nx-1), 0, -0.5f*sp*(nz-1));
  for (uint z=0;z<nz;++z) for (uint x=0;x<nx;++x) { Vertex v; (off + sp*Vec3(float(x),0,float(z))).StoreFloat3(&v.mPosition); v.mInvMass = im(x,z); s->mVertices.push_back(v); }
  auto vi=[nx](uint x,uint z){return x+z*nx;};
  for (uint z=0;z<nz-1;++z) for (uint x=0;x<nx-1;++x) { s->AddFace(SoftBodySharedSettings::Face(vi(x,z),vi(x,z+1),vi(x+1,z))); s->AddFace(SoftBodySharedSettings::Face(vi(x+1,z),vi(x,z+1),vi(x+1,z+1))); }
  s->CreateConstraints(&a,1,bt);
  return s;
}

int main(int argc, char **argv) {
  uint N = argc > 1? atoi(argv[1]) : 31; float fr = argc > 2? atof(argv[2]) : 0.2f; float cm = argc > 3? atof(argv[3]) : 0.0f; float y0 = argc > 4? atof(argv[4]) : 1.5f;
  RegisterDefaultAllocator(); Factory::sInstance = new Factory(); RegisterTypes();
  TempAllocatorImpl temp(64 << 20); JobSystemSingleThreaded js(cMaxPhysicsJobs);
  BPL bpl; OVB ovb; OLP olp;
  using A = SoftBodySharedSettings::VertexAttributes;
  for (int scene = 0; scene < 2; ++scene) {
    PhysicsSystem ps; ps.Init(1024, 0, 1024, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, 0), EActivation::DontActivate);
    if (scene == 0) bi.CreateAndAddBody(BodyCreationSettings(new SphereShape(0.5f), RVec3(0, 0.5f, 0), Quat::sIdentity(), EMotionType::Static, 0), EActivation::DontActivate);
    else bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3::sReplicate(0.4f), 0.05f), RVec3(0, 0.4f, 0), Quat::sIdentity(), EMotionType::Static, 0), EActivation::DontActivate);
    Ref<SoftBodySharedSettings> s = Cloth(N, N, 0.1f, [](uint, uint){ return 1.0f; }, A(cm, cm, FLT_MAX), SoftBodySharedSettings::EBendType::Distance);
    s->Optimize();
    SoftBodyCreationSettings sb(s, RVec3(0, y0, 0), Quat::sIdentity(), 1); sb.mFriction = fr;
    Body *b = bi.CreateSoftBody(sb); bi.AddBody(b->GetID(), EActivation::Activate);
    auto *mp = static_cast<SoftBodyMotionProperties *>(b->GetMotionProperties());
    float deepest = -1e9f;
    for (int step = 0; step < 300; ++step) {
      ps.Update(1.0f / 60.0f, 1, &temp, &js);
      RMat44 com = b->GetCenterOfMassTransform();
      for (uint i = 0; i < mp->GetVertices().size(); ++i) {
        Vec3 p = Vec3(com * mp->GetVertex(i).mPosition);
        float d;
        if (scene == 0) d = (p - Vec3(0, 0.5f, 0)).Length() - 0.5f;
        else { Vec3 q = (p - Vec3(0, 0.4f, 0)).Abs() - Vec3::sReplicate(0.35f); d = Vec3::sMax(q, Vec3::sZero()).Length() + min(q.ReduceMax(), 0.0f) - 0.05f; }
        float pen = max(-d, -p.GetY());
        if (pen > 0.05f && deepest <= 0.05f) printf("scene %d step %d v %u (%f %f %f) d %f\n", scene, step, i, p.GetX(), p.GetY(), p.GetZ(), d);
        deepest = max(deepest, pen);
      }
    }
    RMat44 com = b->GetCenterOfMassTransform();
    RVec3 c = com * mp->GetVertex(N * N / 2).mPosition;
    float ms = 0; for (auto &v : mp->GetVertices()) ms = max(ms, v.mVelocity.Length());
    printf("scene %d deepest %f center (%f %f %f) active %d maxspeed %f\n", scene, deepest, c.GetX(), c.GetY(), c.GetZ(), b->IsActive(), ms);
  }
  {
    // A soft cube on the floor with a dynamic box dropped on top of it.
    PhysicsSystem ps; ps.Init(1024, 0, 1024, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, 0), EActivation::DontActivate);
    BodyID box = bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3::sReplicate(0.25f), 0.05f), RVec3(0.1f, 2.0f, 0.0f), Quat::sIdentity(), EMotionType::Dynamic, 1), EActivation::Activate);
    SoftBodyCreationSettings sb(SoftBodySharedSettings::sCreateCube(5, 0.25f), RVec3(0, 1, 0), Quat::sIdentity(), 1);
    sb.mAllowSleeping = false;
    Body *b = bi.CreateSoftBody(sb); bi.AddBody(b->GetID(), EActivation::Activate);
    auto *mp = static_cast<SoftBodyMotionProperties *>(b->GetMotionProperties());
    for (int step = 1; step <= 120; ++step) {
      ps.Update(1.0f / 60.0f, 1, &temp, &js);
      if (step == 30 || step == 60 || step == 120) {
        RVec3 p = b->GetPosition(); RVec3 bp = bi.GetPosition(box); Vec3 bv = bi.GetLinearVelocity(box);
        RVec3 w = b->GetCenterOfMassTransform() * mp->GetVertex(124).mPosition;
        printf("cube step %d pos (%.7f %.7f %.7f) vol %.7f v124 (%.7f %.7f %.7f) box (%.7f %.7f %.7f) boxv (%.7f %.7f %.7f)\n", step, p.GetX(), p.GetY(), p.GetZ(), mp->GetVolume(), w.GetX(), w.GetY(), w.GetZ(), bp.GetX(), bp.GetY(), bp.GetZ(), bv.GetX(), bv.GetY(), bv.GetZ());
      }
    }
  }
  for (float rest : { 0.0f, 0.9f }) {
    PhysicsSystem ps; ps.Init(1024, 0, 1024, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, 0), EActivation::DontActivate);
    SoftBodyCreationSettings sb(SoftBodySharedSettings::sCreateCube(5, 0.25f), RVec3(0, 3, 0), Quat::sIdentity(), 1);
    sb.mRestitution = rest;
    Body *b = bi.CreateSoftBody(sb); bi.AddBody(b->GetID(), EActivation::Activate);
    printf("rest %.1f:", rest);
    for (int step = 0; step < 120; ++step) { ps.Update(1.0f / 60.0f, 1, &temp, &js); if (step % 5 == 0) printf(" %.4f", b->GetPosition().GetY()); }
    printf("\n");
  }
  {
    const uint NX = 10, NZ = 50; const float SP = 0.5f; const int NJ = 11; const float BY = 20.0f;
    auto pose_at = [&](float t) {
      Array<Mat44> pose(NJ);
      pose[0] = Mat44::sTranslation(Vec3(0.0f, BY, -0.5f * (NZ - 1) * SP));
      for (int i = 1; i < NJ; ++i) { float amp = 0.25f * min(t, 2.0f); pose[i] = Mat44::sRotationX(amp * Sin(0.25f * JPH_PI * i + 2.0f * t)) * Mat44::sTranslation(Vec3(0, 0, (NZ - 1) * SP / (NJ - 1))); }
      for (int i = 1; i < NJ; ++i) pose[i] = pose[i - 1] * pose[i];
      return pose;
    };
    PhysicsSystem ps; ps.Init(1024, 0, 1024, 1024, bpl, ovb, olp);
    BodyInterface &bi = ps.GetBodyInterface();
    bi.CreateAndAddBody(BodyCreationSettings(new BoxShape(Vec3(100, 1, 100), 0.0f), RVec3(0, -1, 0), Quat::sIdentity(), EMotionType::Static, 0), EActivation::DontActivate);
    Ref<SoftBodySharedSettings> s = Cloth(NX, NZ, SP, [](uint, uint z) { return z == 0 || z == NZ - 1? 0.0f : 1.0f; }, A(1.0e-5f, 1.0e-5f, 1.0e-5f), SoftBodySharedSettings::EBendType::None);
    for (auto &e : s->mEdgeConstraints) e.mCompliance = 1.0e-3f;
    Array<Mat44> bind = pose_at(0.0f);
    for (Mat44 &m : bind) m = Mat44::sTranslation(Vec3(0, -BY, 0)) * m;
    for (int i = 0; i < NJ; ++i) s->mInvBindMatrices.push_back(SoftBodySharedSettings::InvBind(i, bind[i].Inversed()));
    for (uint v = 0; v < s->mVertices.size(); ++v) {
      SoftBodySharedSettings::Skinned sk(v, s->mVertices[v].mInvMass > 0.0f? 2.0f : 0.0f, 0.1f, 40.0f);
      int cj = -1, pj = -1; float cd = FLT_MAX, pd = FLT_MAX;
      for (int i = 0; i < NJ; ++i) { float d = abs(s->mVertices[v].mPosition.z - bind[i].GetTranslation().GetZ()); if (d < cd) { pj = cj; pd = cd; cj = i; cd = d; } else if (d < pd) { pj = i; pd = d; } }
      if (cd == 0.0f) sk.mWeights[0] = SoftBodySharedSettings::SkinWeight(cj, 1.0f);
      else { sk.mWeights[0] = SoftBodySharedSettings::SkinWeight(cj, 1.0f / cd); sk.mWeights[1] = SoftBodySharedSettings::SkinWeight(pj, 1.0f / pd); sk.NormalizeWeights(); }
      s->mSkinnedConstraints.push_back(sk);
    }
    s->CalculateSkinnedConstraintNormals(); s->Optimize();
    Body *b = bi.CreateSoftBody(SoftBodyCreationSettings(s, RVec3(0, BY, 0), Quat::sIdentity(), 1)); bi.AddBody(b->GetID(), EActivation::Activate);
    auto *mp = static_cast<SoftBodyMotionProperties *>(b->GetMotionProperties());
    float t = 0;
    auto skin = [&](bool hard) { RMat44 com = b->GetCenterOfMassTransform(); Array<Mat44> pose = pose_at(t); Mat44 off = com.InversedRotationTranslation().ToMat44(); for (Mat44 &m : pose) m = off * m; mp->SkinVertices(com, pose.data(), NJ, hard, temp); };
    skin(true);
    for (int step = 1; step <= 240; ++step) {
      t += 1.0f / 60.0f; skin(false); ps.Update(1.0f / 60.0f, 1, &temp, &js);
      if (step % 20 == 0) for (uint vi : { 255u, 403u }) { RVec3 w = b->GetCenterOfMassTransform() * mp->GetVertex(vi).mPosition; printf("cape step %d v%u (%.7f %.7f %.7f)\n", step, vi, w.GetX(), w.GetY(), w.GetZ()); }
    }
  }
  return 0;
}
